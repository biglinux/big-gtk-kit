// SPDX-FileCopyrightText: 2026 BigLinux contributors
// SPDX-License-Identifier: MIT

//! A systemd service of the system, over its bus: whether this machine has it,
//! whether it runs or starts with the computer, and starting, stopping and
//! enabling it. A change goes through polkit with interactive authorization, so
//! the person's authentication agent asks for the administrator's password.

use zbus::Connection;
use zbus::proxy::MethodFlags;
use zbus::zvariant::OwnedObjectPath;

const SYSTEMD: &str = "org.freedesktop.systemd1";
const SYSTEMD_PATH: &str = "/org/freedesktop/systemd1";
const MANAGER: &str = "org.freedesktop.systemd1.Manager";
const UNIT: &str = "org.freedesktop.systemd1.Unit";

async fn manager(system: &Connection) -> zbus::Result<zbus::Proxy<'_>> {
    zbus::Proxy::new(system, SYSTEMD, SYSTEMD_PATH, MANAGER).await
}

/// The first of `units` this machine has, with whether it starts with the
/// computer; `None` when it has none of them. Distributions name one service
/// differently (`smb` and `smbd`), so a caller lists every name.
///
/// `GetUnitFileState` refusing is how systemd says "no such unit".
pub async fn installed(system: &Connection, units: &[&str]) -> Option<(String, bool)> {
    let manager = manager(system).await.ok()?;
    for unit in units {
        if let Ok(state) = manager
            .call::<_, _, String>("GetUnitFileState", &(unit,))
            .await
        {
            // `enabled-runtime` lasts until the next boot; `static` and `alias`
            // have nothing to enable. Only the plain word means "comes back".
            return Some(((*unit).to_owned(), state == "enabled"));
        }
    }
    None
}

/// `unit`'s `ActiveState`, and whether a job for it is still queued or
/// running; `None` when systemd could not be asked.
///
/// `LoadUnit` rather than `GetUnit`: a unit that exists and has never run is
/// not loaded, and `GetUnit` answers it as it answers a unit that does not
/// exist.
async fn unit_state(system: &Connection, unit: &str) -> Option<(String, bool)> {
    let path = manager(system)
        .await
        .ok()?
        .call::<_, _, OwnedObjectPath>("LoadUnit", &(unit,))
        .await
        .ok()?;
    // One `GetAll`: systemd answers it from one state, so a job that ends
    // meanwhile cannot pair its old `ActiveState` with no `Job`.
    let properties = zbus::fdo::PropertiesProxy::builder(system)
        .destination(SYSTEMD)
        .ok()?
        .path(path)
        .ok()?
        .cache_properties(zbus::proxy::CacheProperties::No)
        .build()
        .await
        .ok()?
        .get_all(zbus::names::InterfaceName::from_static_str_unchecked(UNIT))
        .await
        .ok()?;
    let state = String::try_from(properties.get("ActiveState")?.try_clone().ok()?).ok()?;
    // `Job` is the pending job's id and path; id 0 is no job.
    let (job, _) =
        <(u32, OwnedObjectPath)>::try_from(properties.get("Job")?.try_clone().ok()?).ok()?;
    Some((state, job != 0))
}

/// Whether `unit` runs or is starting; a reload leaves it running.
pub async fn running(system: &Connection, unit: &str) -> bool {
    unit_state(system, unit).await.is_some_and(|(state, _)| {
        matches!(
            state.as_str(),
            "active" | "activating" | "reloading" | "refreshing"
        )
    })
}

/// Whether `unit` got where it was sent: `None` while it is still on its way,
/// or when systemd could not be asked. A start queued behind another unit
/// leaves it `inactive` until its job runs, so a pending job is never settled.
/// `failed` is a settled answer: the job ran and the service is not there.
pub async fn settled_running(system: &Connection, unit: &str) -> Option<bool> {
    let (state, pending) = unit_state(system, unit).await?;
    if pending {
        return None;
    }
    match state.as_str() {
        "active" | "reloading" | "refreshing" => Some(true),
        "inactive" | "failed" => Some(false),
        _ => None,
    }
}

/// Whether `unit` starts with the computer; `None` when systemd could not be
/// asked.
pub async fn enabled(system: &Connection, unit: &str) -> Option<bool> {
    let state = manager(system)
        .await
        .ok()?
        .call::<_, _, String>("GetUnitFileState", &(unit,))
        .await
        .ok()?;
    Some(state == "enabled")
}

/// Start or stop `unit` now. Only the job is queued: [`settled_running`] says
/// when it got there.
///
/// # Errors
///
/// systemd's refusal, polkit's included, or a bus that did not answer.
pub async fn set_running(system: &Connection, unit: &str, wanted: bool) -> zbus::Result<()> {
    let method = if wanted { "StartUnit" } else { "StopUnit" };
    // "replace" is systemd's ordinary job mode: whatever was queued for this
    // unit gives way to what was just asked for.
    manager(system)
        .await?
        .call_with_flags::<_, _, OwnedObjectPath>(
            method,
            MethodFlags::AllowInteractiveAuth.into(),
            &(unit, "replace"),
        )
        .await
        .map(drop)
}

/// Make `unit` start with the computer, or stop it doing so.
///
/// # Errors
///
/// As [`set_running`].
pub async fn set_enabled(system: &Connection, unit: &str, wanted: bool) -> zbus::Result<()> {
    let manager = manager(system).await?;
    let units = [unit];
    if wanted {
        // `runtime = false` writes it to disk; `force = true` replaces a link
        // that is already there rather than failing on it.
        manager
            .call_with_flags::<_, _, (bool, Vec<(String, String, String)>)>(
                "EnableUnitFiles",
                MethodFlags::AllowInteractiveAuth.into(),
                &(&units[..], false, true),
            )
            .await?;
    } else {
        manager
            .call_with_flags::<_, _, Vec<(String, String, String)>>(
                "DisableUnitFiles",
                MethodFlags::AllowInteractiveAuth.into(),
                &(&units[..], false),
            )
            .await?;
    }
    // systemd answers from the state it had before the link moved until it
    // reloads. The change stands without it.
    let _: Result<Option<()>, _> = manager
        .call_with_flags("Reload", MethodFlags::AllowInteractiveAuth.into(), &())
        .await;
    Ok(())
}

#[cfg(all(test, feature = "test-bus"))]
mod tests {
    use super::*;
    use zbus::zvariant::ObjectPath;

    const SMBD: &str = "/org/freedesktop/systemd1/unit/smbd_2eservice";
    const QUEUED: &str = "/org/freedesktop/systemd1/unit/queued_2eservice";
    const RELOADING: &str = "/org/freedesktop/systemd1/unit/reloading_2eservice";

    /// systemd on a machine that has `smbd.service`, never started; a unit
    /// whose start waits in the queue; and one reloading.
    struct Manager;

    #[zbus::interface(name = "org.freedesktop.systemd1.Manager")]
    impl Manager {
        #[zbus(name = "GetUnitFileState")]
        fn get_unit_file_state(&self, unit: &str) -> zbus::fdo::Result<String> {
            match unit {
                "smbd.service" => Ok("disabled".to_owned()),
                _ => Err(zbus::fdo::Error::FileNotFound(format!(
                    "No such file: {unit}"
                ))),
            }
        }

        #[zbus(name = "LoadUnit")]
        fn load_unit(&self, unit: &str) -> zbus::fdo::Result<OwnedObjectPath> {
            match unit {
                "smbd.service" => Ok(ObjectPath::from_static_str_unchecked(SMBD).into()),
                "queued.service" => Ok(ObjectPath::from_static_str_unchecked(QUEUED).into()),
                "reloading.service" => Ok(ObjectPath::from_static_str_unchecked(RELOADING).into()),
                _ => Err(zbus::fdo::Error::Failed(format!("no unit {unit}"))),
            }
        }

        // A never-started unit is not loaded: `GetUnit` refuses it as it refuses
        // a unit that does not exist.
        #[zbus(name = "GetUnit")]
        fn get_unit(&self, unit: &str) -> zbus::fdo::Result<OwnedObjectPath> {
            Err(zbus::fdo::Error::Failed(format!("Unit {unit} not loaded.")))
        }
    }

    struct Unit {
        state: &'static str,
        job: u32,
    }

    #[zbus::interface(name = "org.freedesktop.systemd1.Unit")]
    impl Unit {
        #[zbus(property)]
        fn active_state(&self) -> String {
            self.state.to_owned()
        }

        #[zbus(property)]
        fn job(&self) -> (u32, OwnedObjectPath) {
            let path = if self.job == 0 {
                "/"
            } else {
                "/org/freedesktop/systemd1/job/7"
            };
            (self.job, ObjectPath::from_static_str_unchecked(path).into())
        }
    }

    /// The name this machine gives the service is found among the names
    /// distributions use, and a stopped one that never ran reads as stopped,
    /// not as missing.
    #[test]
    fn stopped_service_found_by_its_name() {
        let dir = std::env::temp_dir().join(format!("system-service-{}", std::process::id()));
        let (mut daemon, address) =
            crate::test_bus::activating(&dir, "org.example.Unused").expect("dbus-daemon");
        let _systemd = zbus::blocking::connection::Builder::address(address.as_str())
            .expect("an address")
            .name(SYSTEMD)
            .expect("a name")
            .serve_at(SYSTEMD_PATH, Manager)
            .expect("the manager")
            .serve_at(
                SMBD,
                Unit {
                    state: "inactive",
                    job: 0,
                },
            )
            .expect("the unit")
            .serve_at(
                QUEUED,
                Unit {
                    state: "inactive",
                    job: 7,
                },
            )
            .expect("the queued unit")
            .serve_at(
                RELOADING,
                Unit {
                    state: "reloading",
                    job: 0,
                },
            )
            .expect("the reloading unit")
            .build()
            .expect("the stand-in systemd");
        let answers = zbus::block_on(async {
            let bus = zbus::connection::Builder::address(address.as_str())?
                .build()
                .await?;
            let found = installed(&bus, &["smb.service", "smbd.service"]).await;
            let missing = installed(&bus, &["nmb.service"]).await;
            let runs = running(&bus, "smbd.service").await;
            let settled = settled_running(&bus, "smbd.service").await;
            let queued = settled_running(&bus, "queued.service").await;
            let reloading = (
                running(&bus, "reloading.service").await,
                settled_running(&bus, "reloading.service").await,
            );
            zbus::Result::Ok((found, missing, runs, settled, queued, reloading))
        });
        let _ = daemon.kill();
        let _ = daemon.wait();
        let _ = std::fs::remove_dir_all(&dir);
        let (found, missing, runs, settled, queued, reloading) = answers.expect("the bus answered");
        assert_eq!(found, Some(("smbd.service".to_owned(), false)));
        assert_eq!(missing, None);
        assert!(!runs);
        assert_eq!(settled, Some(false));
        assert_eq!(queued, None, "a start waiting in the queue has not settled");
        assert_eq!(
            reloading,
            (true, Some(true)),
            "a reload leaves the service running"
        );
    }
}
