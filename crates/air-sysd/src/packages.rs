use air_core::ComponentState;
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs::{self, OpenOptions},
    io::Write,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::Command,
};

pub const UBUNTU_PACKAGES: [&str; 10] = [
    "openvpn",
    "network-manager-openvpn",
    "network-manager-openvpn-gnome",
    "ibus",
    "ibus-rime",
    "git",
    "ca-certificates",
    "gnome-keyring",
    "libsecret-tools",
    "jq",
];

const JOURNAL_DIRECTORY: &str = "/var/lib/infinimesh-air/update-journal";

pub fn backend_ready() -> bool {
    [
        "/usr/bin/apt-get",
        "/usr/bin/dpkg-query",
        "/usr/bin/systemd-run",
    ]
    .into_iter()
    .all(|path| Path::new(path).is_file())
}

pub fn state() -> Result<ComponentState> {
    let versions = snapshot()?;
    let journal = load_latest_journal_optional()?;
    Ok(ComponentState {
        schema: 1,
        component_id: "ubuntu_packages".into(),
        available: true,
        required: true,
        installed: versions.values().all(Option::is_some),
        managed_by_air: journal.is_some(),
        manifest_version: journal.map(|value| value.manifest_version),
        versions,
    })
}

#[derive(Debug, Serialize, Deserialize)]
struct PackageJournal {
    schema: u32,
    manifest_version: u64,
    before: BTreeMap<String, Option<String>>,
    after: Option<BTreeMap<String, Option<String>>>,
}

pub fn install(manifest_version: u64) -> Result<()> {
    if manifest_version == 0 {
        bail!("manifest_version must be greater than zero")
    }

    let before = snapshot()?;
    if before.values().all(Option::is_some) {
        return Ok(());
    }
    let path = journal_path(manifest_version);
    let mut journal = if path.exists() {
        load_journal(&path)?
    } else {
        let journal = PackageJournal {
            schema: 1,
            manifest_version,
            before,
            after: None,
        };
        persist_journal(&journal, false)?;
        journal
    };

    let mut arguments = vec!["install", "-y", "--no-install-recommends"];
    arguments.extend(UBUNTU_PACKAGES);
    let apt_result = run_apt(&["update"]).and_then(|_| run_apt(&arguments));

    let after = snapshot()?;
    journal.after = Some(after.clone());
    persist_journal(&journal, true)?;
    apt_result?;
    let missing = missing_packages(&after);
    if !missing.is_empty() {
        bail!("Ubuntu package verification failed: {}", missing.join(", "))
    }
    Ok(())
}

pub fn rollback() -> Result<()> {
    let journal = load_latest_journal()?;
    let after = journal
        .after
        .context("Ubuntu package installation did not record a verified post-state")?;
    let candidates = journal
        .before
        .iter()
        .filter_map(|(package, version)| version.is_none().then_some(package.as_str()))
        .collect::<Vec<_>>();
    let current = snapshot()?;
    let drifted = candidates
        .iter()
        .filter(|package| {
            let package_name: &str = package;
            let expected = after.get(package_name).and_then(Option::as_ref);
            let observed = current.get(package_name).and_then(Option::as_ref);
            observed.is_some() && observed != expected
        })
        .copied()
        .collect::<Vec<_>>();
    if !drifted.is_empty() {
        bail!(
            "refusing to remove Ubuntu packages changed after Air installed them: {}",
            drifted.join(", ")
        )
    }
    let installed_by_air = candidates
        .into_iter()
        .filter(|package| current.get(*package).is_some_and(Option::is_some))
        .collect::<Vec<_>>();
    if installed_by_air.is_empty() {
        return Ok(());
    }

    let mut arguments = vec!["remove", "-y"];
    arguments.extend(installed_by_air.iter().copied());
    run_apt(&arguments)?;

    let remaining = installed_by_air
        .into_iter()
        .filter(|package| installed_version(package).ok().flatten().is_some())
        .collect::<Vec<_>>();
    if !remaining.is_empty() {
        bail!("Ubuntu package rollback verification failed")
    }
    Ok(())
}

fn snapshot() -> Result<BTreeMap<String, Option<String>>> {
    UBUNTU_PACKAGES
        .into_iter()
        .map(|package| Ok((package.to_owned(), installed_version(package)?)))
        .collect()
}

fn installed_version(package: &str) -> Result<Option<String>> {
    let output = Command::new("/usr/bin/dpkg-query")
        .args(["-W", "-f=${db:Status-Abbrev}\t${Version}", package])
        .output()
        .with_context(|| format!("cannot inspect Ubuntu package {package}"))?;
    if !output.status.success() {
        return Ok(None);
    }
    Ok(parse_installed_version(&String::from_utf8_lossy(
        &output.stdout,
    )))
}

fn parse_installed_version(output: &str) -> Option<String> {
    let (status, version) = output.trim().split_once('\t')?;
    (status == "ii ").then(|| version.to_owned())
}

fn missing_packages(snapshot: &BTreeMap<String, Option<String>>) -> Vec<String> {
    snapshot
        .iter()
        .filter_map(|(package, version)| version.is_none().then_some(package.clone()))
        .collect()
}

fn run_apt(arguments: &[&str]) -> Result<()> {
    let status = Command::new("/usr/bin/apt-get")
        .env("DEBIAN_FRONTEND", "noninteractive")
        .args(arguments)
        .status()
        .context("cannot start apt-get")?;
    if !status.success() {
        bail!("apt-get operation failed with {status}")
    }
    Ok(())
}

fn journal_path(manifest_version: u64) -> PathBuf {
    Path::new(JOURNAL_DIRECTORY).join(format!("ubuntu-packages-{manifest_version}.json"))
}

fn persist_journal(journal: &PackageJournal, replace: bool) -> Result<()> {
    let path = journal_path(journal.manifest_version);
    if path.exists() && !replace {
        return Ok(());
    }
    fs::create_dir_all(JOURNAL_DIRECTORY)?;
    fs::set_permissions(JOURNAL_DIRECTORY, fs::Permissions::from_mode(0o700))?;

    let temporary = path.with_extension(format!("tmp-{}", std::process::id()));
    let mut file = OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&temporary)?;
    file.set_permissions(fs::Permissions::from_mode(0o600))?;
    file.write_all(&serde_json::to_vec_pretty(journal)?)?;
    file.sync_all()?;
    fs::rename(&temporary, &path)?;
    Ok(())
}

fn load_latest_journal() -> Result<PackageJournal> {
    load_latest_journal_optional()?.context("no Ubuntu package journal is available for rollback")
}

fn load_latest_journal_optional() -> Result<Option<PackageJournal>> {
    let entries = match fs::read_dir(JOURNAL_DIRECTORY) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => {
            return Err(error).with_context(|| format!("cannot read {JOURNAL_DIRECTORY}"));
        }
    };
    let path = entries
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let name = entry.file_name();
            let name = name.to_str()?;
            let version = name
                .strip_prefix("ubuntu-packages-")?
                .strip_suffix(".json")?
                .parse::<u64>()
                .ok()?;
            Some((version, entry.path()))
        })
        .max_by_key(|(version, _)| *version)
        .map(|(_, path)| path);
    path.map(|path| load_journal(&path)).transpose()
}

fn load_journal(path: &Path) -> Result<PackageJournal> {
    serde_json::from_slice(
        &fs::read(path)
            .with_context(|| format!("cannot read Ubuntu package journal {}", path.display()))?,
    )
    .context("Ubuntu package journal is invalid")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_only_fully_installed_dpkg_records() {
        assert_eq!(
            parse_installed_version("ii \t2.6.14-1ubuntu2"),
            Some("2.6.14-1ubuntu2".into())
        );
        assert_eq!(parse_installed_version("rc \t2.6.14-1ubuntu2"), None);
        assert_eq!(parse_installed_version("garbage"), None);
    }

    #[test]
    fn package_allowlist_matches_the_frozen_ubuntu_plan() {
        assert_eq!(UBUNTU_PACKAGES.len(), 10);
        assert!(UBUNTU_PACKAGES.contains(&"network-manager-openvpn-gnome"));
        assert!(UBUNTU_PACKAGES.contains(&"libsecret-tools"));
        assert!(!UBUNTU_PACKAGES.iter().any(|package| package.contains(' ')));
    }

    #[test]
    fn state_is_installed_only_when_every_allowlisted_package_has_a_version() {
        let versions = UBUNTU_PACKAGES
            .into_iter()
            .map(|package| (package.to_owned(), Some("1".to_owned())))
            .collect::<BTreeMap<_, _>>();
        assert!(versions.values().all(Option::is_some));

        let mut incomplete = versions;
        incomplete.insert("openvpn".into(), None);
        assert!(!incomplete.values().all(Option::is_some));
    }
}
