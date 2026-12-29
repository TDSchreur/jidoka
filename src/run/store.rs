//! The run records and the one way to change them safely.

use super::*;

/// The run records, shared by clones: usage is collected in the background on a clone.
#[derive(Clone)]
pub(crate) struct RunStore {
    shared: Arc<Shared>,
}

struct Shared {
    path: PathBuf,
    runs: Mutex<Vec<Run>>,
    collection: Collection,
}

/// Serializes the parts of a run that gates read.
///
/// The collector-owned fields, which gates never read and background collectors write meanwhile, are listed
/// only here and blanked, so they cannot make a slow gate check fail spuriously: the Pull request status,
/// Token usage, run reports, CI outcomes and the timestamps. A slow change applies its outcome to the
/// stored run, so the values collected meanwhile are kept.
fn gate_view(run: &Run) -> Result<Vec<u8>, String> {
    let mut view = run.clone();
    view.pr_status = None;
    view.usage = None;
    view.run_reports.clear();
    view.ci_outcomes.clear();
    view.updated_at = None;
    view.agent_updated_at = None;
    serde_json::to_vec(&view).map_err(|e| e.to_string())
}

/// Who changed a run, which decides what [`RunStore::change`] records on it.
#[derive(Clone, Copy)]
enum Stamp {
    /// The agent: both timestamps, and gate checks in flight are invalidated.
    Agent,
    /// The dashboard, or an update that only records review Findings: `updated_at` only, and gate checks in
    /// flight are invalidated.
    Dashboard,
    /// A gate result was appended: both timestamps; gate checks in flight stay valid, as they tolerate this.
    Gate,
    /// A background collector stored data that gates do not read: no stamp, gate checks stay valid.
    Collector,
}

enum UpdateSource {
    Report,
    WorkspaceReady,
}

/// What an edit decided.
enum Edit {
    Save,
    /// A collector's edit that changed the lifecycle at `at`, read by the collector.
    ///
    /// It is stamped like a dashboard change (`updated_at`, gate checks in flight invalidated) and marked
    /// on the Timeline, not as agent activity.
    SaveLifecycle {
        at: u64,
    },
    /// Nothing to change: the run is neither stamped nor saved.
    Skip,
}

/// What an advance records on the run along with its Stage exit.
#[derive(Clone, Debug, Default)]
pub(crate) struct AdvanceMetadata {
    pub(crate) activity: Option<String>,
    pub(crate) summaries: SummariesUpdate,
    pub(crate) sessions: Vec<String>,
    pub(crate) agent_homes: BTreeMap<String, String>,
}

impl AdvanceMetadata {
    fn apply(self, run: &mut Run) {
        if let Some(activity) = self.activity {
            run.activity = Some(activity);
        }
        self.summaries.apply(run);
        run.record_sessions(self.sessions);
        run.record_agent_homes(self.agent_homes);
    }
}

/// How the gate results may differ from a snapshot when a slow gate check is saved.
enum Gates {
    Unchanged,
    /// Results appended since the snapshot are merged, unless one repeats this result.
    MayAppend(GateResult),
}

const CHANGED_WHILE_CHECKING: &str = "The run changed while checking gates; try again";

/// Why [`RunStore::change_with`] failed, so callers can word each case their own way.
enum ChangeError<E> {
    Edit(E),
    Lock(String),
    Clock(io::Error),
    Save(io::Error),
}

/// Whether the stored `current` run changed since `snapshot` in a way that invalidates a gate check.
fn conflicts(current: &Run, snapshot: &Run, gates: &Gates) -> Result<bool, String> {
    if current.gate_generation != snapshot.gate_generation {
        return Ok(true);
    }
    let snapshot_view = gate_view(snapshot)?;
    match gates {
        Gates::Unchanged => Ok(gate_view(current)? != snapshot_view),
        Gates::MayAppend(result) => {
            let mut comparison = current.clone();
            comparison.gates = snapshot.gates.clone();
            Ok(gate_view(&comparison)? != snapshot_view
                || !current.gates.starts_with(&snapshot.gates)
                || current.gates[snapshot.gates.len()..].iter().any(|gate| {
                    gate.gate == result.gate
                        && gate.ticket == result.ticket
                        && gate.check == result.check
                }))
        }
    }
}

impl RunStore {
    pub(crate) fn open(path: &Path) -> io::Result<Self> {
        Ok(Self {
            shared: Arc::new(Shared {
                path: path.to_owned(),
                runs: Mutex::new(load_runs(path)?),
                collection: Collection::default(),
            }),
        })
    }

    pub(crate) fn usage_collection(&self) -> &Collection {
        &self.shared.collection
    }

    pub(crate) fn list(&self) -> io::Result<Vec<Run>> {
        Ok(self.shared.runs.lock().map_err(lock_error)?.clone())
    }

    pub(crate) fn get(&self, id: &str) -> io::Result<Option<Run>> {
        Ok(self
            .shared
            .runs
            .lock()
            .map_err(lock_error)?
            .iter()
            .find(|run| run.id == id)
            .cloned())
    }

    pub(crate) fn create(&self, new: NewRun) -> io::Result<Run> {
        new.validate()?;
        let mut runs = self.shared.runs.lock().map_err(lock_error)?;
        let id = new_id(|candidate| runs.iter().any(|run| run.id == candidate))?;
        let created = updated_now()?;
        let run = Run {
            gate_generation: 0,
            gates: Vec::new(),
            stage_exits: Vec::new(),
            id,
            title: new.title,
            project: new.project,
            stage: Stage::Define,
            status: RunStatus::Running,
            activity: None,
            blocking_reason: None,
            block_source: None,
            rework: None,
            rework_history: Vec::new(),
            updated_at: Some(created),
            agent_updated_at: Some(created),
            repository: new.repository,
            worktree: None,
            branch: None,
            workspace_removed: false,
            base_commit: None,
            mode: None,
            spec: None,
            pr: None,
            tickets: Vec::new(),
            unticketed_attempt: None,
            last_work_attempt: 0,
            ticket_reports: Vec::new(),
            run_reports: Vec::new(),
            findings: Vec::new(),
            summaries: BTreeMap::new(),
            timeline: Vec::new(),
            events: Vec::new(),
            ci_outcomes: Vec::new(),
            finished_at: None,
            completion: None,
            sessions: new.session.into_iter().collect(),
            agent_homes: new.agent_homes,
            usage: None,
            pr_status: None,
            merged_during_rework: None,
            model_routing: new.model_routing,
        };
        let mut run = run;
        let created = run.updated_at.unwrap_or(0);
        mark(&mut run, created, None);
        runs.push(run.clone());
        if let Err(error) = save_records(&self.shared.path, &runs) {
            runs.pop();
            return Err(error);
        }
        Ok(run)
    }

    /// Locks the store, applies `edit` to a copy of the run, stamps it and saves it.
    ///
    /// `edit` gets the copy and the time of the change, read once for the whole change; collector changes
    /// go through [`collect`](Self::collect) and read no time. An error from `edit` changes nothing, and a
    /// failed save restores the stored run. `Ok(None)` means there is no run with this id.
    fn change(
        &self,
        id: &str,
        stamp: Stamp,
        edit: impl FnOnce(&mut Run, u64) -> io::Result<Edit>,
    ) -> io::Result<Option<Run>> {
        self.change_with(id, stamp, edit)
            .map_err(|error| match error {
                ChangeError::Edit(e) | ChangeError::Clock(e) | ChangeError::Save(e) => e,
                ChangeError::Lock(_) => io::Error::other("run storage lock was poisoned"),
            })
    }

    fn change_with<E>(
        &self,
        id: &str,
        stamp: Stamp,
        edit: impl FnOnce(&mut Run, u64) -> Result<Edit, E>,
    ) -> Result<Option<Run>, ChangeError<E>> {
        let mut runs = self
            .shared
            .runs
            .lock()
            .map_err(|e| ChangeError::Lock(e.to_string()))?;
        let Some(index) = runs.iter().position(|run| run.id == id) else {
            return Ok(None);
        };
        let now = match stamp {
            // Collector edits come through `collect`, which hands them no time, so the clock is not read.
            Stamp::Collector => 0,
            _ => updated_now().map_err(ChangeError::Clock)?,
        };
        let mut next = runs[index].clone();
        let (stamp, now) = match edit(&mut next, now).map_err(ChangeError::Edit)? {
            Edit::Save => (stamp, now),
            Edit::SaveLifecycle { at } => {
                mark(&mut next, at, None);
                (Stamp::Dashboard, at)
            }
            Edit::Skip => return Ok(Some(runs[index].clone())),
        };
        match stamp {
            Stamp::Agent => {
                next.updated_at = Some(now);
                next.agent_updated_at = Some(now);
                next.gate_generation = next.gate_generation.wrapping_add(1);
            }
            Stamp::Dashboard => {
                next.updated_at = Some(now);
                next.gate_generation = next.gate_generation.wrapping_add(1);
            }
            Stamp::Gate => {
                next.updated_at = Some(now);
                next.agent_updated_at = Some(now);
            }
            Stamp::Collector => {}
        }
        let old = std::mem::replace(&mut runs[index], next);
        if let Err(error) = save_records(&self.shared.path, &runs) {
            runs[index] = old;
            return Err(ChangeError::Save(error));
        }
        Ok(Some(runs[index].clone()))
    }

    /// Stores what a background collector gathered: no stamp, and gate checks in flight stay valid.
    ///
    /// The edit gets no time; one that changes the lifecycle reads it and returns [`Edit::SaveLifecycle`].
    fn collect(
        &self,
        id: &str,
        edit: impl FnOnce(&mut Run) -> io::Result<Edit>,
    ) -> io::Result<Option<Run>> {
        self.change(id, Stamp::Collector, |run, _| edit(run))
    }

    /// For changes that need a slow check first: `check` runs unlocked on a snapshot of the run and returns
    /// what `merge` needs. Once the store is locked again, the run must not have changed since the snapshot
    /// (see [`conflicts`]); then `merge` applies the outcome to the stored run and the change is saved like
    /// [`change`](Self::change).
    fn change_from_snapshot<T>(
        &self,
        id: &str,
        stamp: Stamp,
        check: impl FnOnce(&Run) -> Result<(Gates, T), String>,
        merge: impl FnOnce(&mut Run, T, u64) -> Result<(), String>,
    ) -> Result<(), String> {
        let not_found = || format!("Run {id} not found");
        let snapshot = self
            .get(id)
            .map_err(|e| format!("Could not read the run: {e}"))?
            .ok_or_else(not_found)?;
        let (gates, value) = check(&snapshot)?;
        let saved = self.change_with(id, stamp, |current, now| {
            if conflicts(current, &snapshot, &gates)? {
                return Err(CHANGED_WHILE_CHECKING.to_string());
            }
            merge(current, value, now)?;
            Ok(Edit::Save)
        });
        match saved {
            Ok(Some(_)) => Ok(()),
            Ok(None) => Err(not_found()),
            Err(ChangeError::Edit(message) | ChangeError::Lock(message)) => Err(message),
            Err(ChangeError::Clock(e)) => Err(format!("Could not read the time: {e}")),
            Err(ChangeError::Save(e)) => Err(format!("Could not save the run: {e}")),
        }
    }

    /// [`Self::update_noting`] with a git that reads nothing, without the notes.
    #[cfg(test)]
    pub(crate) fn update(&self, id: &str, update: UpdateRun) -> io::Result<Option<Run>> {
        self.update_with(id, update, &crate::git::ReadOnlyGit)
    }

    /// [`Self::update_noting`] without the notes.
    #[cfg(test)]
    pub(crate) fn update_with(
        &self,
        id: &str,
        update: UpdateRun,
        git: &dyn crate::git::Git,
    ) -> io::Result<Option<Run>> {
        Ok(self.update_noting(id, update, git)?.map(|(run, _)| run))
    }

    /// Applies an update and returns a note for each part it left out, such as an already recorded review comment.
    ///
    /// The update is applied to a copy first, so an inconsistent update changes nothing, and the stored record is
    /// restored when saving fails. Commits for Findings are read through `git`.
    ///
    /// # Errors
    ///
    /// Returns an invalid-input error when the update is inconsistent with the run, and the store's error when the
    /// runs cannot be read or saved.
    pub(crate) fn update_noting(
        &self,
        id: &str,
        update: UpdateRun,
        git: &dyn crate::git::Git,
    ) -> io::Result<Option<(Run, Vec<String>)>> {
        self.apply_update(id, update, git, UpdateSource::Report)
    }

    fn apply_update(
        &self,
        id: &str,
        update: UpdateRun,
        git: &dyn crate::git::Git,
        source: UpdateSource,
    ) -> io::Result<Option<(Run, Vec<String>)>> {
        update.validate().map_err(io_invalid)?;
        // Review Findings alone are not the agent at work, so they leave a stopped agent's signal standing.
        // The caller of such an update is an observer, so its session and agent home are not recorded either.
        let observer = update.only_review_findings();
        let stamp = if observer {
            Stamp::Dashboard
        } else {
            Stamp::Agent
        };
        let mut notes = Vec::new();
        let changed = self.change(id, stamp, |next, updated_at| {
            if matches!(source, UpdateSource::WorkspaceReady) {
                if next.status == RunStatus::Done || next.worktree.is_some() {
                    return Err(io_invalid(
                        "Only an unfinished run without a worktree can record a new workspace",
                    ));
                }
                if !matches!(update.worktree, FieldUpdate::Set(_)) {
                    return Err(io_invalid("Workspace ready requires a worktree"));
                }
            }
            if let FieldUpdate::Set(mode) = update.mode {
                if next.mode.is_some_and(|stored| stored != mode) {
                    return Err(io_invalid("The workflow mode is already initialized"));
                }
                if next.mode.is_none() {
                    let stage = next.stage;
                    reports::observe_skill(next, mode.name(), stage, updated_at);
                    next.mode = Some(mode);
                }
            }
            let started_with = match &update.activity {
                FieldUpdate::Set(text) => Some(text.clone()),
                _ => None,
            };
            update.activity.apply(&mut next.activity);
            if matches!(update.worktree, FieldUpdate::Set(_)) {
                next.workspace_removed = false;
            }
            update.worktree.apply(&mut next.worktree);
            update.branch.apply(&mut next.branch);
            update.base_commit.map_hex().apply(&mut next.base_commit);
            update.spec.apply(&mut next.spec);
            update.pr.apply(&mut next.pr);
            notes = update
                .findings
                .apply(
                    next,
                    &FindingsContext {
                        stage: next.stage,
                        at: updated_at,
                        git,
                    },
                )
                .map_err(io_invalid)?;
            update.tickets.apply(next).map_err(io_invalid)?;
            update.reports.apply(next, updated_at).map_err(io_invalid)?;
            update.routing.apply(next).map_err(io_invalid)?;
            update.summaries.apply(next);
            if next.completion.is_some() {
                next.check_finish_summary().map_err(io_invalid)?;
            }
            if !observer {
                next.record_sessions(update.sessions);
                next.record_agent_homes(update.agent_homes);
            }
            if matches!(source, UpdateSource::WorkspaceReady)
                && next.block_source == Some(LifecycleSource::Workspace)
            {
                next.resume("Workspace ready", LifecycleSource::Workspace, updated_at)
                    .map_err(io_invalid)?;
            }
            // Where the work is now, for attributing token usage.
            mark(next, updated_at, started_with);
            Ok(Edit::Save)
        })?;
        Ok(changed.map(|run| (run, notes)))
    }

    /// Applies an explicit lifecycle request under the store lock, with a host that a Rework from done cannot read.
    #[cfg(test)]
    pub(crate) fn transition(
        &self,
        id: &str,
        request: LifecycleRequest,
    ) -> io::Result<Option<Run>> {
        self.transition_with(id, request, &crate::git::ReadOnlyGit)
    }

    /// [`Self::transition`], reading the worktree through `git`, with a host that a Rework from done cannot read.
    #[cfg(test)]
    pub(crate) fn transition_with(
        &self,
        id: &str,
        request: LifecycleRequest,
        git: &dyn crate::git::Git,
    ) -> io::Result<Option<Run>> {
        let host =
            crate::pr::host::FakeHost::new(vec![Err("This test reads no pull request".into())]);
        self.transition_live(id, request, git, &host)
    }

    /// Applies an explicit lifecycle request under the store lock, reading the worktree through `git`.
    ///
    /// A Rework from done first reads the run's pull request through `host`, before the store is locked, and needs
    /// it open.
    ///
    /// # Errors
    ///
    /// Returns an invalid-input error when the run refuses the request, including a Rework from done whose pull
    /// request is not open or cannot be read, and the store's error when the runs cannot be read or saved.
    pub(crate) fn transition_live(
        &self,
        id: &str,
        request: LifecycleRequest,
        git: &dyn crate::git::Git,
        host: &dyn crate::pr::host::PrHost,
    ) -> io::Result<Option<Run>> {
        if let LifecycleRequest::WorkspaceReady { update } = request {
            let updated = self.apply_update(id, *update, git, UpdateSource::WorkspaceReady)?;
            return Ok(updated.map(|(run, _)| run));
        }
        let open_pr = match &request {
            LifecycleRequest::Rework {
                findings,
                decision,
                to,
            } => self.open_pr_of_done_run(id, findings, decision.as_deref(), *to, host)?,
            _ => None,
        };
        self.change(id, Stamp::Agent, |run, now| {
            match request {
                LifecycleRequest::Block { reason } => {
                    run.block(&reason, LifecycleSource::Agent, now)
                }
                LifecycleRequest::Resume { source } => {
                    run.resume(&source, LifecycleSource::Agent, now)
                }
                LifecycleRequest::Rework { .. }
                    if run.status == RunStatus::Done && run.pr != open_pr =>
                {
                    Err("The run changed while its pull request was read; try again".into())
                }
                LifecycleRequest::Rework {
                    findings,
                    decision,
                    to,
                } => run
                    .check_rework(&findings, decision.as_deref(), to)
                    .and_then(|_| run.worktree_head(git))
                    .and_then(|head| {
                        run.leave(
                            Exit::Rework {
                                findings,
                                decision,
                                to,
                                head,
                            },
                            now,
                        )
                    }),
                LifecycleRequest::WorkspaceBlocked { reason } => {
                    if run.block_source == Some(LifecycleSource::Workspace) {
                        run.refresh_block(&reason, LifecycleSource::Workspace, now)
                    } else {
                        run.block(&reason, LifecycleSource::Workspace, now)
                    }
                }
                LifecycleRequest::WorkspaceCleanedUp { worktree, branch } => {
                    if run.worktree.is_none() && run.branch.is_none() {
                        return Ok(Edit::Skip);
                    }
                    if run.worktree != worktree || run.branch != branch {
                        return Err(io_invalid("The recorded workspace changed during cleanup"));
                    }
                    run.workspace_removed |= worktree.is_some();
                    run.worktree = None;
                    run.branch = None;
                    run.activity = Some(super::lifecycle::CLEANED_UP_WORKSPACE.into());
                    Ok(())
                }
                LifecycleRequest::WorkspaceDiscarded { worktree, branch } => {
                    if run.completion == Some(super::Completion::Discarded) {
                        return Ok(Edit::Skip);
                    }
                    if run.worktree != worktree || run.branch != branch {
                        return Err(io_invalid("The recorded workspace changed during discard"));
                    }
                    run.workspace_removed |= worktree.is_some();
                    run.worktree = None;
                    run.branch = None;
                    run.status = RunStatus::Done;
                    run.finished_at.get_or_insert(now);
                    run.completion = Some(super::Completion::Discarded);
                    run.activity = Some(super::lifecycle::DISCARDED_WORKSPACE.into());
                    run.blocking_reason = None;
                    run.block_source = None;
                    Ok(())
                }
                LifecycleRequest::WorkspaceReady { .. } => {
                    Err("Workspace update was already handled".into())
                }
            }
            .map_err(io_invalid)?;
            mark(run, now, None);
            Ok(Edit::Save)
        })
    }

    /// For a Rework from done, the run's pull request, read live through `host` and found open (ADR-0044).
    ///
    /// A draft counts as open. `None` when the run is not done. A Rework the run refuses anyway is refused before
    /// the host is asked, and one whose pull request cannot be read is refused with the host's message.
    fn open_pr_of_done_run(
        &self,
        id: &str,
        findings: &[ClassifiedFinding],
        decision: Option<&str>,
        to: Stage,
        host: &dyn crate::pr::host::PrHost,
    ) -> io::Result<Option<String>> {
        let Some(snapshot) = self.get(id)? else {
            return Ok(None);
        };
        if snapshot.status != RunStatus::Done {
            return Ok(None);
        }
        snapshot
            .check_rework(findings, decision, to)
            .map_err(io_invalid)?;
        let url = snapshot
            .pr
            .ok_or_else(|| io_invalid("The run has no pull request"))?;
        let state = host.state(&url).map_err(|problem| {
            io_invalid(format!(
                "Could not read the pull request {url}: {}",
                problem.0
            ))
        })?;
        if !matches!(
            state,
            crate::pr::state::PrState::Open | crate::pr::state::PrState::Draft
        ) {
            return Err(io_invalid(format!(
                "The run is done and its pull request is {}, so it can no longer start a Rework; start a new run for the follow-up",
                state.label()
            )));
        }
        Ok(Some(url))
    }

    /// Records the gate result `check` returns for a snapshot, merging independent concurrent gate results.
    ///
    /// # Errors
    ///
    /// Returns a message when the run is missing, `check` refuses, the run changed in a way that
    /// invalidates the result, the run holds too many gate results, or it cannot be saved.
    pub(crate) fn record_gate(
        &self,
        id: &str,
        check: impl FnOnce(&Run) -> Result<GateResult, String>,
    ) -> Result<(), String> {
        self.change_from_snapshot(
            id,
            Stamp::Gate,
            |snapshot| {
                let result = check(snapshot)?;
                Ok((Gates::MayAppend(result.clone()), result))
            },
            |current, result, now| {
                if current.gates.len() >= MAX_GATE_RESULTS {
                    return Err(format!(
                        "A run can hold at most {MAX_GATE_RESULTS} gate results"
                    ));
                }
                current.gates.push(result);
                mark(current, now, None);
                Ok(())
            },
        )
    }

    /// Leaves the run's Stage with the exit `check` decides. `check` runs unlocked on a snapshot with
    /// `metadata` applied (the Finish summary gate reads summaries) and never changes the stored run. Once
    /// the store is locked again and the run has not changed since the snapshot (see [`conflicts`]), the
    /// metadata and the exit are applied to the stored run, both at one clock reading.
    ///
    /// # Errors
    ///
    /// Returns a message when the run is missing, `check` refuses, the run changed while checking, the run
    /// cannot leave its Stage this way, or it cannot be saved.
    pub(crate) fn advance(
        &self,
        id: &str,
        metadata: AdvanceMetadata,
        check: impl FnOnce(&Run) -> Result<Exit, String>,
    ) -> Result<(), String> {
        let activity = metadata.activity.clone();
        let for_view = metadata.clone();
        self.change_from_snapshot(
            id,
            Stamp::Agent,
            |snapshot| {
                let mut view = snapshot.clone();
                for_view.apply(&mut view);
                Ok((Gates::Unchanged, check(&view)?))
            },
            |current, exit, now| {
                metadata.apply(current);
                current.leave(exit, now)?;
                mark(current, now, activity);
                Ok(())
            },
        )
    }

    /// Brings the run in line with the latest pause its log shows (`None` when it shows none). A running
    /// run is blocked for an unresumed pause; a run this method blocked takes the reason of the current
    /// pause, and is set running again once the log shows later activity or no pause at all. Only a state
    /// the dashboard itself set is changed: never a block or reason the agent set, a done run, or a run the
    /// agent updated after the pause began, unless an explicit request remains unanswered and the agent
    /// has not resumed the run since that request.
    pub(crate) fn apply_pause(
        &self,
        id: &str,
        latest: Option<&Pause>,
        requested: bool,
    ) -> io::Result<()> {
        self.change(id, Stamp::Dashboard, |next, now| {
            let agent_at = next.agent_updated_at.or(next.updated_at);
            let automatic = next.automatically_blocked();
            let resumed_since = |at: u64| {
                next.events.iter().any(|event| {
                    event.kind == super::RunEventKind::Resumed
                        && event.source == Some(LifecycleSource::Agent)
                        && event.at >= at
                })
            };
            match (next.status, latest) {
                (
                    RunStatus::Running,
                    Some(
                        pause @ Pause {
                            resumed_at: None, ..
                        },
                    ),
                ) if (requested && !resumed_since(pause.at)) || Some(pause.at) >= agent_at => {
                    next.block(pause.kind.reason(), LifecycleSource::Pause, pause.at)
                }
                (
                    RunStatus::Blocked,
                    Some(
                        pause @ Pause {
                            resumed_at: None, ..
                        },
                    ),
                ) if automatic && next.blocking_reason.as_deref() != Some(pause.kind.reason()) => {
                    next.refresh_block(pause.kind.reason(), LifecycleSource::Pause, pause.at)
                }
                (
                    RunStatus::Blocked,
                    Some(Pause {
                        resumed_at: Some(at),
                        ..
                    }),
                ) if automatic => {
                    next.resume("Agent activity resumed", LifecycleSource::Pause, *at)
                }
                (RunStatus::Blocked, None) if automatic => next.resume(
                    "Pause cleared from the agent log",
                    LifecycleSource::Pause,
                    now,
                ),
                _ => return Ok(Edit::Skip),
            }
            .map_err(io_invalid)?;
            next.agent_updated_at = agent_at;
            Ok(Edit::Save)
        })
        .map(|_| ())
    }

    /// Replaces the usage of a run. A failed save leaves the stored usage as it was.
    pub(crate) fn set_usage(&self, id: &str, usage: Usage) -> io::Result<()> {
        self.collect(id, |run| {
            if let Some(routing) = &run.model_routing {
                let warnings = routing_warnings(run, routing, &usage);
                reconcile_routing_warnings(&mut run.run_reports, warnings, usage.collected_at);
            }
            run.usage = Some(usage);
            Ok(Edit::Save)
        })
        .map(|_| ())
    }

    /// Records the skills the session logs show used as run skill reports, each once per stage; skills the
    /// agent already reported are not repeated. Saves only when a report was added.
    pub(crate) fn observe_skills(
        &self,
        id: &str,
        skills: &[crate::usage::token_usage::UsedSkill],
    ) -> io::Result<()> {
        if skills.is_empty() {
            return Ok(());
        }
        self.collect(id, |run| {
            let mut added = false;
            for skill in skills {
                added |= reports::observe_skill(run, &skill.name, skill.stage, skill.at);
            }
            Ok(if added { Edit::Save } else { Edit::Skip })
        })
        .map(|_| ())
    }

    /// Stores the state of a Run's pull request, only while the Run still records that pull request: an update
    /// that changed it in the meantime wins. A failed save leaves the stored state as it was.
    #[cfg(test)]
    pub(crate) fn set_pr_status(&self, id: &str, status: PrStatus) -> io::Result<()> {
        self.collect(id, |run| {
            if run.pr.as_deref() != Some(status.url.as_str()) {
                return Ok(Edit::Skip);
            }
            run.pr_status = Some(status);
            Ok(Edit::Save)
        })
        .map(|_| ())
    }

    /// Records a CI outcome the run saw on `head`. Returns false when the run does not exist.
    pub(crate) fn record_ci_outcome(
        &self,
        id: &str,
        head: &str,
        outcome: crate::pr::wait::Outcome,
    ) -> io::Result<bool> {
        let at = updated_now()?;
        let found = self.collect(id, |run| {
            Ok(if crate::pr::wait::observe_ci(run, head, outcome, at) {
                Edit::Save
            } else {
                Edit::Skip
            })
        })?;
        Ok(found.is_some())
    }

    /// Records a host result and its run transition together, only for the current pull request.
    pub(crate) fn record_pr_result(&self, id: &str, status: PrStatus) -> io::Result<PrResult> {
        let mut result = PrResult::Discarded;
        let found = self.collect(id, |run| {
            if run.pr.as_deref() != Some(status.url.as_str())
                || run
                    .pr_status
                    .as_ref()
                    .is_some_and(|previous| !status.supersedes(previous))
            {
                return Ok(Edit::Skip);
            }
            let now = updated_now()?;
            let changed = crate::pr::state::follow_up(run, &status, now).map_err(io_invalid)?;
            result = PrResult::Accepted { changed };
            run.pr_status = Some(status);
            Ok(if changed {
                Edit::SaveLifecycle { at: now }
            } else {
                Edit::Save
            })
        })?;
        Ok(if found.is_some() {
            result
        } else {
            PrResult::Missing
        })
    }

    /// Removes only the Run record. Returns whether a Run with this id existed.
    pub(crate) fn delete(&self, id: &str) -> io::Result<bool> {
        let mut runs = self.shared.runs.lock().map_err(lock_error)?;
        let Some(index) = runs.iter().position(|run| run.id == id) else {
            return Ok(false);
        };
        let removed = runs.remove(index);
        if let Err(error) = save_records(&self.shared.path, &runs) {
            runs.insert(index, removed);
            return Err(error);
        }
        Ok(true)
    }
}

/// A model routing warning that a run's usage supports for one finished Stage.
struct RoutingWarning {
    stage: Stage,
    /// The text up to the assigned models, which identifies the warning when an override changes them.
    subject: String,
    assigned: String,
}

/// The warnings `usage` supports for the finished Stages of `run`, one per Stage and model.
fn routing_warnings(run: &Run, routing: &ModelRouting, usage: &Usage) -> Vec<RoutingWarning> {
    let mut warnings: Vec<RoutingWarning> = Vec::new();
    for row in usage
        .rows
        .iter()
        .filter(|row| routing.counts_model_usage(&row.model))
    {
        let completed = run.status == RunStatus::Done
            || run
                .timeline
                .windows(2)
                .any(|marks| marks[0].stage == row.stage && marks[1].stage != row.stage);
        // The coordinator keeps its own model; only subagent usage is judged against the routing.
        // Without a current route, coordinator and subagent work may both be legitimate.
        if let Some(choice) = routing.choice_for(row.stage).or_else(|| {
            (row.stage == Stage::Finish)
                .then(|| routing.choice_for(Stage::Build))
                .flatten()
        }) && completed
            && crate::usage::token_usage::has_judged_subagents(&row.subagents, &row.carried_over)
            && !routing.allows_model(row.stage, &row.model)
        {
            // Log model names are untrusted and can exceed a run report's size limit.
            let model: String = row.model.chars().take(50).collect();
            let subject = format!(
                "{}{} subagent usage recorded model {} while ",
                crate::routing::WARNING_PREFIX,
                row.stage.name(),
                crate::run::inspect::shown(&model)
            );
            // Rows are also split by ticket and rework, so a Stage and model can appear more than once.
            if !warnings.iter().any(|warning| warning.subject == subject) {
                let assigned = choice
                    .entries()
                    .map(|entry| entry.model.as_str())
                    .collect::<Vec<_>>()
                    .join(" or ");
                warnings.push(RoutingWarning {
                    stage: row.stage,
                    subject,
                    assigned,
                });
            }
        }
    }
    warnings
}

/// Keeps the stored warnings that are still supported, drops the others and appends the new ones.
fn reconcile_routing_warnings(
    reports: &mut Vec<RunReport>,
    mut warnings: Vec<RoutingWarning>,
    at: u64,
) {
    reports.retain(|report| {
        if !matches!(report.kind, ReportKind::Activity)
            || !report.text.starts_with(crate::routing::WARNING_PREFIX)
        {
            return true;
        }
        // A kept warning is taken off the list, so a stored duplicate of it finds none and is dropped.
        let supported = warnings.iter().position(|warning| {
            warning.stage == report.stage && report.text.starts_with(&warning.subject)
        });
        supported.map(|index| warnings.remove(index)).is_some()
    });
    let room = MAX_REPORTS_PER_RUN.saturating_sub(reports.len());
    reports.extend(warnings.into_iter().take(room).map(|warning| RunReport {
        kind: ReportKind::Activity,
        text: format!("{}{} was assigned", warning.subject, warning.assigned),
        stage: warning.stage,
        at,
    }));
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PrResult {
    Accepted { changed: bool },
    Discarded,
    Missing,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pr::state::PrState;
    use crate::stages::Gate;
    use crate::test_support::TestDir;

    fn store_with_run(dir: &TestDir) -> (RunStore, String) {
        let store = RunStore::open(&dir.0.path().join("runs.json")).unwrap();
        let run = crate::test_support::new_run(&store, "task");
        (store, run.id)
    }

    fn gate(gate: Gate, ticket: &str) -> GateResult {
        GateResult {
            gate,
            stage: Stage::Build,
            rework: None,
            passed: true,
            evidence: None,
            commit: None,
            ticket: Some(ticket.into()),
            work_attempt: None,
            check: None,
            skipped_checks: Vec::new(),
        }
    }

    fn append(store: &RunStore, id: &str, result: GateResult) {
        store
            .change(id, Stamp::Gate, |run, _| {
                run.gates.push(result);
                Ok(Edit::Save)
            })
            .unwrap();
    }

    /// Records `result` through a slow check during which `meanwhile` changes the store.
    fn record_during(
        store: &RunStore,
        id: &str,
        result: GateResult,
        meanwhile: impl FnOnce(),
    ) -> Result<(), String> {
        store.change_from_snapshot(
            id,
            Stamp::Gate,
            |_| {
                meanwhile();
                Ok((Gates::MayAppend(result.clone()), result))
            },
            |current, result, _| {
                current.gates.push(result);
                Ok(())
            },
        )
    }

    #[test]
    fn a_failed_save_restores_the_stored_run() {
        let dir = TestDir::new();
        let (store, id) = store_with_run(&dir);
        let before = store.get(&id).unwrap().unwrap();
        // A directory at the temp file name `save_records` writes to makes the save fail.
        std::fs::create_dir(dir.0.path().join("runs.json.tmp")).unwrap();
        let result = store.change(&id, Stamp::Agent, |run, _| {
            run.title = "changed".into();
            Ok(Edit::Save)
        });
        assert!(result.is_err());
        let after = store.get(&id).unwrap().unwrap();
        assert_eq!(after.title, before.title);
        assert_eq!(after.gate_generation, before.gate_generation);
    }

    #[test]
    fn a_gate_check_conflicts_with_a_changed_generation_or_gate_view() {
        let dir = TestDir::new();
        let (store, id) = store_with_run(&dir);
        let conflict = CHANGED_WHILE_CHECKING;

        let generation = store.change_from_snapshot(
            &id,
            Stamp::Agent,
            |_| {
                // An agent change bumps the generation, even one that changes nothing a gate reads.
                store
                    .change(&id, Stamp::Agent, |_, _| Ok(Edit::Save))
                    .unwrap();
                Ok((Gates::Unchanged, ()))
            },
            |_, (), _| Ok(()),
        );
        assert_eq!(generation, Err(conflict.into()));

        let view = store.change_from_snapshot(
            &id,
            Stamp::Collector,
            |_| {
                // A change a gate reads, without the generation bump.
                store
                    .collect(&id, |run| {
                        run.title = "renamed".into();
                        Ok(Edit::Save)
                    })
                    .unwrap();
                Ok((Gates::Unchanged, ()))
            },
            |_, (), _| Ok(()),
        );
        assert_eq!(view, Err(conflict.into()));
    }

    #[test]
    fn an_advance_keeps_what_a_collector_stored_during_its_check() {
        let dir = TestDir::new();
        let (store, id) = store_with_run(&dir);
        store
            .update(
                &id,
                parse_update(&["--mode", "fast", "--pr", "https://example.test/pr/1"]).unwrap(),
            )
            .unwrap();
        let usage: Usage =
            serde_json::from_value(serde_json::json!({"status":"tracked","collected_at":7}))
                .unwrap();
        let metadata = AdvanceMetadata {
            activity: Some("Building".into()),
            ..AdvanceMetadata::default()
        };
        store
            .advance(&id, metadata, |snapshot| {
                assert_eq!(snapshot.activity.as_deref(), Some("Building"));
                store
                    .set_pr_status(
                        &id,
                        PrStatus {
                            url: "https://example.test/pr/1".into(),
                            state: PrState::Open,
                            reason: None,
                            checked_at: 7,
                            worktree_in_merge: crate::pr::state::WorktreeInMerge::Contained,
                        },
                    )
                    .unwrap();
                store.set_usage(&id, usage.clone()).unwrap();
                let skill = crate::usage::token_usage::UsedSkill {
                    stage: Stage::Define,
                    name: "grilling".into(),
                    at: 7,
                };
                store.observe_skills(&id, &[skill]).unwrap();
                Ok(Exit::Override {
                    reason: "Spec agreed by hand".into(),
                })
            })
            .unwrap();
        let run = store.get(&id).unwrap().unwrap();
        assert_eq!(run.stage, Stage::Build);
        assert_eq!(run.activity.as_deref(), Some("Building"));
        assert_eq!(run.pr_status.unwrap().checked_at, 7);
        assert_eq!(run.usage, Some(usage));
        // The skill report observed during the check is kept, ahead of the forced advance's report.
        let observed = &run.run_reports[run.run_reports.len() - 2];
        assert!(
            matches!(observed.kind, ReportKind::Skill) && observed.at == 7,
            "the skill report observed during the check should precede the forced advance's report, got {:?} at {}",
            observed.kind,
            observed.at
        );
        assert_eq!(
            run.run_reports.last().unwrap().text,
            "Forced advance from define: Spec agreed by hand"
        );
        assert_eq!(run.stage_exits[0].at, run.updated_at.unwrap());
    }

    #[test]
    fn a_gate_result_appended_meanwhile_merges_unless_it_repeats_the_result() {
        let dir = TestDir::new();
        let (store, id) = store_with_run(&dir);
        let other = gate(Gate::Verified, "1");
        record_during(&store, &id, gate(Gate::TicketsDone, "1"), || {
            append(&store, &id, other.clone());
        })
        .unwrap();
        let gates = store.get(&id).unwrap().unwrap().gates;
        assert_eq!(gates.len(), 2);
        assert_eq!(gates[0], other);

        let repeated = record_during(&store, &id, gate(Gate::Verified, "2"), || {
            append(&store, &id, gate(Gate::Verified, "2"));
        });
        assert_eq!(
            repeated,
            Err("The run changed while checking gates; try again".into())
        );
        assert_eq!(store.get(&id).unwrap().unwrap().gates.len(), 3);
    }

    /// Commits read for Findings: every Finding is recorded against `abc1234`.
    struct FixedGit;
    impl crate::git::Git for FixedGit {
        fn git(&self, _: &Path, _: &[&str]) -> Result<String, String> {
            Ok("abc1234".into())
        }
    }

    /// A Full run in Finish with a pull request, whose timestamps are moved back to 1 so a later stamp shows.
    fn finish_run_stamped_at_one(store: &RunStore) -> String {
        let id = crate::test_support::new_run(store, "task").id;
        let setup = crate::run::parse_update(&[
            "--mode",
            "jidoka-full",
            "--worktree",
            "/work/wt",
            "--pr",
            "https://github.com/o/r/pull/7",
        ]);
        store.update_with(&id, setup.unwrap(), &FixedGit).unwrap();
        crate::test_support::advance_to(store, &id, Stage::Finish);
        store
            .collect(&id, |run| {
                run.updated_at = Some(1);
                run.agent_updated_at = Some(1);
                Ok(Edit::Save)
            })
            .unwrap();
        id
    }

    fn update(store: &RunStore, id: &str, options: &[&str]) -> Run {
        let parsed = crate::run::parse_update(options).unwrap();
        store.update_with(id, parsed, &FixedGit).unwrap().unwrap()
    }

    const REVIEW_FINDING: [&str; 6] = [
        "--finding",
        "review",
        "-",
        "Rename it",
        "--review-comment",
        "https://github.com/o/r/pull/7#discussion_r11",
    ];

    /// The agent stopped at 1, when it last updated the run.
    const STOPPED: Pause = Pause {
        kind: PauseKind::AgentStopped,
        at: 1,
        resumed_at: None,
    };

    #[test]
    fn a_review_finding_leaves_a_run_the_dashboard_blocked_blocked() {
        let dir = TestDir::new();
        let store = RunStore::open(&dir.0.path().join("runs.json")).unwrap();
        let id = finish_run_stamped_at_one(&store);
        store.apply_pause(&id, Some(&STOPPED), false).unwrap();

        let run = update(&store, &id, &REVIEW_FINDING);
        assert_eq!(run.status, RunStatus::Blocked);
        assert_eq!(run.agent_updated_at, Some(1));
        assert!(run.updated_at > Some(1));
        let events = run.events.len();

        store.apply_pause(&id, Some(&STOPPED), false).unwrap();
        let run = store.get(&id).unwrap().unwrap();
        assert_eq!(run.status, RunStatus::Blocked);
        assert_eq!(run.events.len(), events);
    }

    #[test]
    fn a_review_finding_does_not_record_the_observer_session_or_agent_home() {
        let dir = TestDir::new();
        let store = RunStore::open(&dir.0.path().join("runs.json")).unwrap();
        let id = finish_run_stamped_at_one(&store);
        store.apply_pause(&id, Some(&STOPPED), false).unwrap();
        let before = store.get(&id).unwrap().unwrap();
        let home = dir.0.path().join("copilot-home");
        let home = format!("copilot={}", home.display());

        let mut options = REVIEW_FINDING.to_vec();
        options.extend(["--session", "watch-session-1", "--agent-home", &home]);
        let run = update(&store, &id, &options);
        assert_eq!(run.agent_updated_at, Some(1));
        assert_eq!(run.sessions, before.sessions);
        assert_eq!(run.agent_homes, before.agent_homes);

        store.apply_pause(&id, Some(&STOPPED), false).unwrap();
        assert_eq!(store.get(&id).unwrap().unwrap().status, RunStatus::Blocked);
    }

    #[test]
    fn a_run_whose_agent_stopped_before_a_review_finding_is_still_blocked() {
        let dir = TestDir::new();
        let store = RunStore::open(&dir.0.path().join("runs.json")).unwrap();
        let id = finish_run_stamped_at_one(&store);
        update(&store, &id, &REVIEW_FINDING[..4]);

        store.apply_pause(&id, Some(&STOPPED), false).unwrap();
        assert_eq!(store.get(&id).unwrap().unwrap().status, RunStatus::Blocked);
    }

    #[test]
    fn any_other_update_is_agent_activity() {
        let dir = TestDir::new();
        let store = RunStore::open(&dir.0.path().join("runs.json")).unwrap();
        let review = &REVIEW_FINDING[..4];
        for options in [
            vec!["--activity", "Fixing"],
            [review, &["--activity", "Fixing"]].concat(),
            [review, &["--finding", "user", "-", "Also log it"]].concat(),
            vec!["--finding", "user", "-", "Also log it"],
        ] {
            let id = finish_run_stamped_at_one(&store);
            let run = update(&store, &id, &options);
            assert!(run.agent_updated_at > Some(1), "{options:?}");
        }
        // Another update records the caller's session.
        let id = finish_run_stamped_at_one(&store);
        let run = update(
            &store,
            &id,
            &["--activity", "Fixing", "--session", "agent-session-1"],
        );
        assert!(run.sessions.contains(&"agent-session-1".to_string()));
    }
}
