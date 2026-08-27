use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, fmt::Display};
use thiserror::Error;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum InstallStep {
    Preflight,
    TrustRoot,
    UbuntuPackages,
    AirPackages,
    AiComponents,
    NetworkComponents,
    InputMethod,
    Rustdesk,
    DeviceService,
    UserServices,
    DeviceIdentity,
    Pairing,
    Verify,
    Complete,
}

impl InstallStep {
    pub const ORDERED: [Self; 14] = [
        Self::Preflight,
        Self::TrustRoot,
        Self::UbuntuPackages,
        Self::AirPackages,
        Self::AiComponents,
        Self::NetworkComponents,
        Self::InputMethod,
        Self::Rustdesk,
        Self::DeviceService,
        Self::UserServices,
        Self::DeviceIdentity,
        Self::Pairing,
        Self::Verify,
        Self::Complete,
    ];

    pub fn previous(self) -> Option<Self> {
        Self::ORDERED
            .iter()
            .position(|step| *step == self)
            .and_then(|index| index.checked_sub(1))
            .map(|index| Self::ORDERED[index])
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum InstallStepState {
    Pending,
    Applying,
    Applied,
    Verified,
    RollingBack,
    RolledBack,
    Failed,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct InstallStepRecord {
    pub state: InstallStepState,
    pub attempts: u32,
    pub updated_at: DateTime<Utc>,
    pub error_code: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct InstallJournal {
    pub schema: u32,
    pub steps: BTreeMap<InstallStep, InstallStepRecord>,
}

impl Default for InstallJournal {
    fn default() -> Self {
        let now = Utc::now();
        Self {
            schema: 1,
            steps: InstallStep::ORDERED
                .into_iter()
                .map(|step| {
                    (
                        step,
                        InstallStepRecord {
                            state: InstallStepState::Pending,
                            attempts: 0,
                            updated_at: now,
                            error_code: None,
                        },
                    )
                })
                .collect(),
        }
    }
}

impl InstallJournal {
    pub fn next_step(&self) -> Option<InstallStep> {
        InstallStep::ORDERED.into_iter().find(|step| {
            self.steps
                .get(step)
                .is_none_or(|record| record.state != InstallStepState::Verified)
        })
    }

    pub fn transition(
        &mut self,
        step: InstallStep,
        next: InstallStepState,
        error_code: Option<String>,
    ) -> Result<(), InvalidTransition> {
        if matches!(
            next,
            InstallStepState::Applying | InstallStepState::Applied | InstallStepState::Verified
        ) && step.previous().is_some_and(|previous| {
            self.steps
                .get(&previous)
                .is_none_or(|record| record.state != InstallStepState::Verified)
        }) {
            return Err(InvalidTransition::PreviousStepIncomplete(step));
        }

        let record = self
            .steps
            .get_mut(&step)
            .ok_or(InvalidTransition::UnknownStep)?;
        let allowed = matches!(
            (record.state, next),
            (InstallStepState::Pending, InstallStepState::Applying)
                | (InstallStepState::Failed, InstallStepState::Applying)
                | (InstallStepState::RolledBack, InstallStepState::Applying)
                | (InstallStepState::Applying, InstallStepState::Applied)
                | (InstallStepState::Applying, InstallStepState::Failed)
                | (InstallStepState::Applied, InstallStepState::Verified)
                | (InstallStepState::Applied, InstallStepState::Failed)
                | (InstallStepState::Applied, InstallStepState::RollingBack)
                | (InstallStepState::Verified, InstallStepState::RollingBack)
                | (InstallStepState::Failed, InstallStepState::RollingBack)
                | (InstallStepState::RollingBack, InstallStepState::RolledBack)
                | (InstallStepState::RollingBack, InstallStepState::Failed)
        );
        if !allowed {
            return Err(InvalidTransition::Invalid {
                step,
                from: record.state,
                to: next,
            });
        }

        if next == InstallStepState::Applying {
            record.attempts += 1;
        }
        record.state = next;
        record.updated_at = Utc::now();
        record.error_code = error_code;
        Ok(())
    }
}

pub trait StepOperation {
    type Error;

    fn check(&self) -> Result<bool, Self::Error>;
    fn apply(&self) -> Result<(), Self::Error>;
    fn verify(&self) -> Result<(), Self::Error>;
    fn rollback(&self) -> Result<(), Self::Error>;
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum InstallPhase {
    Check,
    Apply,
    Verify,
    Rollback,
}

impl Display for InstallPhase {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{}", format!("{self:?}").to_ascii_lowercase())
    }
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum InstallRunError {
    #[error(transparent)]
    Transition(#[from] InvalidTransition),
    #[error("{phase} failed for {step:?}: {message}")]
    Operation {
        step: InstallStep,
        phase: InstallPhase,
        message: String,
    },
    #[error("cannot persist installation state after {step:?}: {message}")]
    Persistence { step: InstallStep, message: String },
}

/// Executes the complete installation plan without requiring callers to advance
/// individual steps. The journal is persisted after every transition so the
/// same plan can safely resume after a reboot or process interruption.
pub fn run_automatically<O, E, F, P, PE>(
    journal: &mut InstallJournal,
    mut operation_for: F,
    mut persist: P,
) -> Result<(), InstallRunError>
where
    O: StepOperation<Error = E>,
    E: Display,
    F: FnMut(InstallStep) -> O,
    P: FnMut(&InstallJournal) -> Result<(), PE>,
    PE: Display,
{
    for step in InstallStep::ORDERED {
        let state = journal
            .steps
            .get(&step)
            .map(|record| record.state)
            .ok_or(InvalidTransition::UnknownStep)?;
        if state == InstallStepState::Verified {
            continue;
        }

        let operation = operation_for(step);
        match state {
            InstallStepState::Applying => {
                transition_and_persist(
                    journal,
                    step,
                    InstallStepState::Failed,
                    Some("interrupted".into()),
                    &mut persist,
                )?;
            }
            InstallStepState::RollingBack => {
                finish_rollback(journal, step, &operation, &mut persist)?;
            }
            _ => {}
        }

        let state = journal.steps[&step].state;
        if state != InstallStepState::Applied {
            transition_and_persist(
                journal,
                step,
                InstallStepState::Applying,
                None,
                &mut persist,
            )?;

            let already_applied = match operation.check() {
                Ok(value) => value,
                Err(error) => {
                    let message = error.to_string();
                    transition_and_persist(
                        journal,
                        step,
                        InstallStepState::Failed,
                        Some("check_failed".into()),
                        &mut persist,
                    )?;
                    return Err(operation_error(step, InstallPhase::Check, message));
                }
            };

            if !already_applied && let Err(error) = operation.apply() {
                let message = error.to_string();
                transition_and_persist(
                    journal,
                    step,
                    InstallStepState::Failed,
                    Some("apply_failed".into()),
                    &mut persist,
                )?;
                transition_and_persist(
                    journal,
                    step,
                    InstallStepState::RollingBack,
                    Some("apply_failed".into()),
                    &mut persist,
                )?;
                finish_rollback(journal, step, &operation, &mut persist)?;
                return Err(operation_error(step, InstallPhase::Apply, message));
            }

            transition_and_persist(journal, step, InstallStepState::Applied, None, &mut persist)?;
        }

        if let Err(error) = operation.verify() {
            let message = error.to_string();
            transition_and_persist(
                journal,
                step,
                InstallStepState::RollingBack,
                Some("verify_failed".into()),
                &mut persist,
            )?;
            finish_rollback(journal, step, &operation, &mut persist)?;
            return Err(operation_error(step, InstallPhase::Verify, message));
        }
        transition_and_persist(
            journal,
            step,
            InstallStepState::Verified,
            None,
            &mut persist,
        )?;
    }
    Ok(())
}

fn finish_rollback<O, E, P, PE>(
    journal: &mut InstallJournal,
    step: InstallStep,
    operation: &O,
    persist: &mut P,
) -> Result<(), InstallRunError>
where
    O: StepOperation<Error = E>,
    E: Display,
    P: FnMut(&InstallJournal) -> Result<(), PE>,
    PE: Display,
{
    match operation.rollback() {
        Ok(()) => {
            transition_and_persist(journal, step, InstallStepState::RolledBack, None, persist)
        }
        Err(error) => {
            let message = error.to_string();
            transition_and_persist(
                journal,
                step,
                InstallStepState::Failed,
                Some("rollback_failed".into()),
                persist,
            )?;
            Err(operation_error(step, InstallPhase::Rollback, message))
        }
    }
}

fn transition_and_persist<P, PE>(
    journal: &mut InstallJournal,
    step: InstallStep,
    state: InstallStepState,
    error_code: Option<String>,
    persist: &mut P,
) -> Result<(), InstallRunError>
where
    P: FnMut(&InstallJournal) -> Result<(), PE>,
    PE: Display,
{
    journal.transition(step, state, error_code)?;
    persist(journal).map_err(|error| InstallRunError::Persistence {
        step,
        message: error.to_string(),
    })
}

fn operation_error(step: InstallStep, phase: InstallPhase, message: String) -> InstallRunError {
    InstallRunError::Operation {
        step,
        phase,
        message,
    }
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum InvalidTransition {
    #[error("unknown installation step")]
    UnknownStep,
    #[error("the previous step is not verified before {0:?}")]
    PreviousStepIncomplete(InstallStep),
    #[error("invalid transition for {step:?}: {from:?} -> {to:?}")]
    Invalid {
        step: InstallStep,
        from: InstallStepState,
        to: InstallStepState,
    },
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::RefCell, rc::Rc};

    #[test]
    fn refuses_to_skip_an_unverified_step() {
        let mut journal = InstallJournal::default();
        let result = journal.transition(InstallStep::TrustRoot, InstallStepState::Applying, None);
        assert_eq!(
            result,
            Err(InvalidTransition::PreviousStepIncomplete(
                InstallStep::TrustRoot
            ))
        );
    }

    #[test]
    fn supports_retry_after_failure() {
        let mut journal = InstallJournal::default();
        journal
            .transition(InstallStep::Preflight, InstallStepState::Applying, None)
            .unwrap();
        journal
            .transition(
                InstallStep::Preflight,
                InstallStepState::Failed,
                Some("clock_invalid".into()),
            )
            .unwrap();
        journal
            .transition(InstallStep::Preflight, InstallStepState::Applying, None)
            .unwrap();
        assert_eq!(journal.steps[&InstallStep::Preflight].attempts, 2);
    }

    #[derive(Clone)]
    struct RecordingOperation {
        step: InstallStep,
        events: Rc<RefCell<Vec<(InstallStep, InstallPhase)>>>,
        fail_verify_at: Option<InstallStep>,
    }

    impl StepOperation for RecordingOperation {
        type Error = String;

        fn check(&self) -> Result<bool, Self::Error> {
            self.events
                .borrow_mut()
                .push((self.step, InstallPhase::Check));
            Ok(false)
        }

        fn apply(&self) -> Result<(), Self::Error> {
            self.events
                .borrow_mut()
                .push((self.step, InstallPhase::Apply));
            Ok(())
        }

        fn verify(&self) -> Result<(), Self::Error> {
            self.events
                .borrow_mut()
                .push((self.step, InstallPhase::Verify));
            if self.fail_verify_at == Some(self.step) {
                Err("independent verification failed".into())
            } else {
                Ok(())
            }
        }

        fn rollback(&self) -> Result<(), Self::Error> {
            self.events
                .borrow_mut()
                .push((self.step, InstallPhase::Rollback));
            Ok(())
        }
    }

    #[test]
    fn automatically_runs_the_whole_plan_and_is_idempotent() {
        let events = Rc::new(RefCell::new(Vec::new()));
        let mut journal = InstallJournal::default();
        let mut snapshots = 0;

        run_automatically(
            &mut journal,
            |step| RecordingOperation {
                step,
                events: Rc::clone(&events),
                fail_verify_at: None,
            },
            |_| {
                snapshots += 1;
                Ok::<_, String>(())
            },
        )
        .unwrap();

        assert!(
            journal
                .steps
                .values()
                .all(|record| record.state == InstallStepState::Verified)
        );
        assert_eq!(events.borrow().len(), InstallStep::ORDERED.len() * 3);
        assert_eq!(snapshots, InstallStep::ORDERED.len() * 3);

        run_automatically(
            &mut journal,
            |step| RecordingOperation {
                step,
                events: Rc::clone(&events),
                fail_verify_at: None,
            },
            |_| Ok::<_, String>(()),
        )
        .unwrap();
        assert_eq!(events.borrow().len(), InstallStep::ORDERED.len() * 3);
    }

    #[test]
    fn rolls_back_a_step_when_independent_verification_fails() {
        let events = Rc::new(RefCell::new(Vec::new()));
        let mut journal = InstallJournal::default();
        let result = run_automatically(
            &mut journal,
            |step| RecordingOperation {
                step,
                events: Rc::clone(&events),
                fail_verify_at: Some(InstallStep::AiComponents),
            },
            |_| Ok::<_, String>(()),
        );

        assert!(matches!(
            result,
            Err(InstallRunError::Operation {
                step: InstallStep::AiComponents,
                phase: InstallPhase::Verify,
                ..
            })
        ));
        assert_eq!(
            journal.steps[&InstallStep::AiComponents].state,
            InstallStepState::RolledBack
        );
        assert_eq!(
            journal.steps[&InstallStep::NetworkComponents].state,
            InstallStepState::Pending
        );
        assert!(
            events
                .borrow()
                .contains(&(InstallStep::AiComponents, InstallPhase::Rollback))
        );
    }

    #[test]
    fn resumes_an_interrupted_step_without_skipping_it() {
        let events = Rc::new(RefCell::new(Vec::new()));
        let mut journal = InstallJournal::default();
        journal
            .transition(InstallStep::Preflight, InstallStepState::Applying, None)
            .unwrap();

        run_automatically(
            &mut journal,
            |step| RecordingOperation {
                step,
                events: Rc::clone(&events),
                fail_verify_at: None,
            },
            |_| Ok::<_, String>(()),
        )
        .unwrap();

        assert_eq!(journal.steps[&InstallStep::Preflight].attempts, 2);
        assert_eq!(
            journal.steps[&InstallStep::Preflight].state,
            InstallStepState::Verified
        );
    }
}
