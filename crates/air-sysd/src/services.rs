use air_core::{ManagedServiceState, ServiceId};
use anyhow::{Context, Result, bail};
use std::{path::Path, process::Command};

const SYSTEMCTL: &str = "/usr/bin/systemctl";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ObservedState {
    enabled: bool,
    running: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ServiceAction {
    Enable,
    Disable,
    Start,
    Stop,
}

pub fn backend_ready() -> bool {
    Path::new(SYSTEMCTL).is_file()
}

pub fn state(service_id: ServiceId) -> Result<ManagedServiceState> {
    let unit = unit_for(service_id)?;
    let observed = if unit_exists(unit)? {
        inspect(unit)?
    } else {
        ObservedState {
            enabled: false,
            running: false,
        }
    };
    Ok(ManagedServiceState {
        schema: 1,
        service_id: wire_id(service_id).into(),
        unit: unit.into(),
        enabled: observed.enabled,
        running: observed.running,
    })
}

pub fn set_state(service_id: ServiceId, enabled: bool, running: bool) -> Result<()> {
    let unit = unit_for(service_id)?;
    if !unit_exists(unit)? {
        if !enabled && !running {
            return Ok(());
        }
        bail!("managed service unit is not installed: {unit}")
    }
    let original = inspect(unit)?;
    let desired = ObservedState { enabled, running };

    if let Err(error) = apply_plan(unit, transition_plan(original, desired)) {
        let rollback = restore(unit, original);
        return Err(match rollback {
            Ok(()) => error.context("service mutation failed; original state was restored"),
            Err(rollback_error) => error.context(format!(
                "service mutation failed and rollback also failed: {rollback_error}"
            )),
        });
    }

    let verified = inspect(unit)?;
    if verified != desired {
        let rollback = restore(unit, original);
        bail!(
            "service verification failed (enabled={}, running={}); rollback={}",
            verified.enabled,
            verified.running,
            if rollback.is_ok() {
                "complete"
            } else {
                "failed"
            }
        )
    }
    Ok(())
}

fn restore(unit: &str, original: ObservedState) -> Result<()> {
    let current = inspect(unit)?;
    apply_plan(unit, transition_plan(current, original))?;
    let restored = inspect(unit)?;
    if restored != original {
        bail!("service rollback verification failed")
    }
    Ok(())
}

fn apply_plan(unit: &str, actions: Vec<ServiceAction>) -> Result<()> {
    for action in actions {
        let verb = match action {
            ServiceAction::Enable => "enable",
            ServiceAction::Disable => "disable",
            ServiceAction::Start => "start",
            ServiceAction::Stop => "stop",
        };
        let status = Command::new(SYSTEMCTL)
            .args([verb, unit])
            .status()
            .with_context(|| format!("cannot run systemctl {verb} for {unit}"))?;
        if !status.success() {
            bail!("systemctl {verb} failed for {unit} with {status}")
        }
    }
    Ok(())
}

fn transition_plan(current: ObservedState, desired: ObservedState) -> Vec<ServiceAction> {
    let mut actions = Vec::new();
    if current.running && !desired.running {
        actions.push(ServiceAction::Stop);
    }
    if current.enabled != desired.enabled {
        actions.push(if desired.enabled {
            ServiceAction::Enable
        } else {
            ServiceAction::Disable
        });
    }
    if !current.running && desired.running {
        actions.push(ServiceAction::Start);
    }
    actions
}

fn inspect(unit: &str) -> Result<ObservedState> {
    Ok(ObservedState {
        enabled: inspect_flag(
            "is-enabled",
            unit,
            &["enabled", "enabled-runtime"],
            &["disabled"],
        )?,
        running: inspect_flag(
            "is-active",
            unit,
            &["active"],
            &["inactive", "failed", "deactivating"],
        )?,
    })
}

fn unit_exists(unit: &str) -> Result<bool> {
    let output = Command::new(SYSTEMCTL)
        .args(["show", "--property=LoadState", "--value", unit])
        .output()
        .with_context(|| format!("cannot inspect systemd unit {unit}"))?;
    let value = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    match value.as_str() {
        "loaded" | "masked" => Ok(true),
        "not-found" | "" => Ok(false),
        _ => bail!("unexpected LoadState for {unit}: {value}"),
    }
}

fn inspect_flag(
    command: &str,
    unit: &str,
    true_values: &[&str],
    false_values: &[&str],
) -> Result<bool> {
    let output = Command::new(SYSTEMCTL)
        .args([command, unit])
        .output()
        .with_context(|| format!("cannot run systemctl {command} for {unit}"))?;
    let value = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    if true_values.contains(&value.as_str()) {
        return Ok(true);
    }
    if false_values.contains(&value.as_str()) {
        return Ok(false);
    }
    bail!("unexpected systemctl {command} state for {unit}: {value}")
}

fn unit_for(service_id: ServiceId) -> Result<&'static str> {
    match service_id {
        ServiceId::AirDeviced => Ok("air-deviced.service"),
        ServiceId::V2raya => Ok("v2raya.service"),
        ServiceId::Rustdesk => Ok("rustdesk.service"),
        _ => bail!(
            "service {} is not managed by this backend",
            wire_id(service_id)
        ),
    }
}

fn wire_id(service_id: ServiceId) -> &'static str {
    match service_id {
        ServiceId::AirDeviced => "air_deviced",
        ServiceId::AirAgentd => "air_agentd",
        ServiceId::AirSysd => "air_sysd",
        ServiceId::HappyInfinimesh => "happy_infinimesh",
        ServiceId::V2raya => "v2raya",
        ServiceId::Rustdesk => "rustdesk",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plan_stops_before_disabling() {
        assert_eq!(
            transition_plan(
                ObservedState {
                    enabled: true,
                    running: true,
                },
                ObservedState {
                    enabled: false,
                    running: false,
                },
            ),
            vec![ServiceAction::Stop, ServiceAction::Disable]
        );
    }

    #[test]
    fn plan_enables_before_starting() {
        assert_eq!(
            transition_plan(
                ObservedState {
                    enabled: false,
                    running: false,
                },
                ObservedState {
                    enabled: true,
                    running: true,
                },
            ),
            vec![ServiceAction::Enable, ServiceAction::Start]
        );
    }

    #[test]
    fn only_system_services_are_root_managed() {
        assert_eq!(
            unit_for(ServiceId::AirDeviced).unwrap(),
            "air-deviced.service"
        );
        assert_eq!(unit_for(ServiceId::V2raya).unwrap(), "v2raya.service");
        assert_eq!(unit_for(ServiceId::Rustdesk).unwrap(), "rustdesk.service");
        assert!(unit_for(ServiceId::AirSysd).is_err());
        assert!(unit_for(ServiceId::AirAgentd).is_err());
    }
}
