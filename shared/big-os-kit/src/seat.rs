// SPDX-FileCopyrightText: 2026 BigLinux contributors
// SPDX-License-Identifier: MIT

//! Whether a desktop is the computer's: only a desktop whose compositor runs
//! in a logind session on a seat may act on the machine's power, as locks,
//! sleep, shutdown or the GPU. A hidden test session started from a terminal
//! or over ssh has a compositor in no session or a seatless one.

use std::io;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;

use zbus::zvariant::OwnedObjectPath;

/// The logind session `compositor` (a process id) runs in, when it is on a
/// seat: the session whose scope holds it, or, for a compositor its login
/// started as a service of the person's own systemd manager (`manager`, on the
/// session bus), the session that service was started for.
///
/// A service is the login's when it carries `XDG_SESSION_ID` in its own
/// environment, as a GNOME shell or a Big Desktop compositor in `session.slice`
/// does; a compositor started from a terminal runs in that terminal's scope,
/// which carries none, so a test session never passes for the computer's.
///
/// # Errors
///
/// Returns logind's or systemd's error when the process is in neither, and a
/// failure when its session has no seat or `compositor` is 0, which logind
/// reads as the caller.
pub async fn seated_session(
    system: &zbus::Connection,
    manager: &zbus::Connection,
    compositor: u32,
) -> zbus::Result<OwnedObjectPath> {
    if compositor == 0 {
        return Err(zbus::Error::Failure(
            "no compositor process to ask logind about".to_owned(),
        ));
    }
    let by_scope = system
        .call_method(
            Some("org.freedesktop.login1"),
            "/org/freedesktop/login1",
            Some("org.freedesktop.login1.Manager"),
            "GetSessionByPID",
            &(compositor,),
        )
        .await;
    let session: OwnedObjectPath = match by_scope {
        Ok(reply) => reply.body().deserialize()?,
        Err(zbus::Error::MethodError(name, _, _))
            if name.as_str() == "org.freedesktop.login1.NoSessionForPID" =>
        {
            session_of_service(system, manager, compositor).await?
        }
        Err(error) => return Err(error),
    };
    let proxy = zbus::Proxy::new(
        system,
        "org.freedesktop.login1",
        session.as_str(),
        "org.freedesktop.login1.Session",
    )
    .await?;
    let (seat, _): (String, OwnedObjectPath) = proxy.get_property("Seat").await?;
    if seat.is_empty() {
        return Err(zbus::Error::Failure(format!(
            "the compositor's session {} has no seat",
            session.as_str()
        )));
    }
    Ok(session)
}

/// The session the service of `manager` that holds `compositor` was started for.
async fn session_of_service(
    system: &zbus::Connection,
    manager: &zbus::Connection,
    compositor: u32,
) -> zbus::Result<OwnedObjectPath> {
    let unit: OwnedObjectPath = manager
        .call_method(
            Some("org.freedesktop.systemd1"),
            "/org/freedesktop/systemd1",
            Some("org.freedesktop.systemd1.Manager"),
            "GetUnitByPID",
            &(compositor,),
        )
        .await?
        .body()
        .deserialize()?;
    let service = zbus::Proxy::new(
        manager,
        "org.freedesktop.systemd1",
        unit.as_str(),
        "org.freedesktop.systemd1.Service",
    )
    .await?;
    let environment: Vec<String> = service.get_property("Environment").await?;
    let id = session_id(&environment).ok_or_else(|| {
        zbus::Error::Failure(format!(
            "the compositor's unit {} was started for no session",
            unit.as_str()
        ))
    })?;
    system
        .call_method(
            Some("org.freedesktop.login1"),
            "/org/freedesktop/login1",
            Some("org.freedesktop.login1.Manager"),
            "GetSession",
            &(id,),
        )
        .await?
        .body()
        .deserialize()
}

/// The session a unit's `environment` names: its last `XDG_SESSION_ID`, as
/// systemd applies it. logind reads an empty id, `self` and `auto` as the
/// caller's own session, which would seat any compositor, so they name none.
fn session_id(environment: &[String]) -> Option<&str> {
    environment
        .iter()
        .rev()
        .find_map(|entry| entry.strip_prefix("XDG_SESSION_ID="))
        .filter(|id| !matches!(*id, "" | "self" | "auto"))
}

/// The Wayland socket `WAYLAND_DISPLAY` names, under `XDG_RUNTIME_DIR` unless
/// it is absolute. Unset is no display: the default `wayland-0` may be
/// another session's.
///
/// # Errors
///
/// Returns `NotFound` when either variable needed is unset.
pub fn wayland_socket() -> io::Result<PathBuf> {
    let unset = |name| io::Error::new(io::ErrorKind::NotFound, format!("{name} is not set"));
    let display =
        PathBuf::from(std::env::var_os("WAYLAND_DISPLAY").ok_or_else(|| unset("WAYLAND_DISPLAY"))?);
    if display.is_absolute() {
        return Ok(display);
    }
    let runtime = std::env::var_os("XDG_RUNTIME_DIR").ok_or_else(|| unset("XDG_RUNTIME_DIR"))?;
    Ok(PathBuf::from(runtime).join(display))
}

/// The process listening on the Wayland socket `socket`, for a program that
/// is no Wayland client itself.
///
/// # Errors
///
/// Returns the OS error when the socket does not answer, and `NotFound` when
/// the compositor runs outside this process's PID namespace.
pub fn compositor_pid(socket: &std::path::Path) -> io::Result<u32> {
    let stream = UnixStream::connect(socket)?;
    let pid = crate::microdaemon::peer_process_id(std::os::fd::AsFd::as_fd(&stream))?;
    if pid == 0 {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "the compositor runs outside this PID namespace",
        ));
    }
    u32::try_from(pid).map_err(io::Error::other)
}

#[cfg(all(test, feature = "test-bus"))]
mod tests {
    use super::*;
    use zbus::zvariant::ObjectPath;

    const SESSION: &str = "/org/freedesktop/login1/session/c1";

    /// A stand-in logind, which answers for every process, pid 0 included,
    /// as logind answers for the caller: with a session on a seat.
    struct Logind;

    #[zbus::interface(name = "org.freedesktop.login1.Manager")]
    impl Logind {
        #[zbus(name = "GetSessionByPID")]
        fn get_session_by_pid(&self, _pid: u32) -> OwnedObjectPath {
            ObjectPath::from_static_str_unchecked(SESSION).into()
        }
    }

    struct Session;

    #[zbus::interface(name = "org.freedesktop.login1.Session")]
    impl Session {
        #[zbus(property)]
        fn seat(&self) -> (String, OwnedObjectPath) {
            (
                "seat0".to_owned(),
                ObjectPath::from_static_str_unchecked("/org/freedesktop/login1/seat/seat0").into(),
            )
        }
    }

    /// A compositor outside this PID namespace reads as pid 0, which names
    /// no session whatever logind answers; a seated compositor's pid does.
    #[test]
    fn hidden_compositor_has_no_session() {
        let dir = std::env::temp_dir().join(format!("seat-logind-{}", std::process::id()));
        let (mut daemon, address) =
            crate::test_bus::activating(&dir, "org.example.Unused").expect("dbus-daemon");
        let _logind = zbus::blocking::connection::Builder::address(address.as_str())
            .expect("an address")
            .name("org.freedesktop.login1")
            .expect("a name")
            .serve_at("/org/freedesktop/login1", Logind)
            .expect("the manager")
            .serve_at(SESSION, Session)
            .expect("the session")
            .build()
            .expect("the stand-in logind");
        let answers = zbus::block_on(async {
            let system = zbus::connection::Builder::address(address.as_str())?
                .build()
                .await?;
            let hidden = seated_session(&system, &system, 0).await;
            let seated = seated_session(&system, &system, 4242).await?;
            zbus::Result::Ok((hidden, seated))
        });
        let _ = daemon.kill();
        let _ = daemon.wait();
        let _ = std::fs::remove_dir_all(&dir);
        let (hidden, seated) = answers.expect("logind answered");
        assert!(hidden.is_err(), "{hidden:?}");
        assert_eq!(seated.as_str(), SESSION);
    }

    /// The compositor's process: one in a service its login started, one in a
    /// terminal's scope.
    const IN_SERVICE: u32 = 42;
    const IN_SCOPE: u32 = 43;
    const SERVICE: &str = "/org/freedesktop/systemd1/unit/big_2dcompositor_2d505_2eservice";
    const SCOPE: &str = "/org/freedesktop/systemd1/unit/app_2dterminal_2escope";

    /// logind's answer for a process in no session's scope.
    #[derive(Debug, zbus::DBusError)]
    #[zbus(prefix = "org.freedesktop.login1")]
    enum LogindError {
        #[zbus(error)]
        ZBus(zbus::Error),
        NoSessionForPID(String),
    }

    /// logind, which finds neither process in a session's scope.
    struct ScopelessLogind;

    #[zbus::interface(name = "org.freedesktop.login1.Manager")]
    impl ScopelessLogind {
        #[zbus(name = "GetSessionByPID")]
        fn get_session_by_pid(&self, pid: u32) -> Result<OwnedObjectPath, LogindError> {
            Err(LogindError::NoSessionForPID(format!(
                "PID {pid} does not belong to any known session"
            )))
        }

        #[zbus(name = "GetSession")]
        fn get_session(&self, id: &str) -> zbus::fdo::Result<OwnedObjectPath> {
            match id {
                "505" => Ok(ObjectPath::from_static_str_unchecked(SESSION).into()),
                _ => Err(zbus::fdo::Error::Failed(format!("no session {id}"))),
            }
        }
    }

    /// Guards: security refusal: ids logind resolves to the caller's session.
    #[test]
    fn unit_session_id() {
        let table: [(&[&str], Option<&str>); 7] = [
            (&["LANG=C", "XDG_SESSION_ID=505"], Some("505")),
            (&["XDG_SESSION_ID=c1"], Some("c1")),
            (&["XDG_SESSION_ID=2", "XDG_SESSION_ID=7"], Some("7")),
            (&["XDG_SESSION_ID=7", "XDG_SESSION_ID=auto"], None),
            (&["XDG_SESSION_ID=self"], None),
            (&["XDG_SESSION_ID="], None),
            (&["XDG_SESSION_IDX=7"], None),
        ];
        for (environment, id) in table {
            let environment: Vec<String> =
                environment.iter().map(|&entry| entry.to_owned()).collect();
            assert_eq!(session_id(&environment), id, "{environment:?}");
        }
    }

    /// The person's systemd manager.
    struct Manager;

    #[zbus::interface(name = "org.freedesktop.systemd1.Manager")]
    impl Manager {
        #[zbus(name = "GetUnitByPID")]
        fn get_unit_by_pid(&self, pid: u32) -> OwnedObjectPath {
            let unit = if pid == IN_SERVICE { SERVICE } else { SCOPE };
            ObjectPath::from_static_str_unchecked(unit).into()
        }
    }

    struct Service;

    #[zbus::interface(name = "org.freedesktop.systemd1.Service")]
    impl Service {
        #[zbus(property)]
        fn environment(&self) -> Vec<String> {
            vec![
                "LANG=pt_BR.UTF-8".to_owned(),
                "XDG_SESSION_ID=505".to_owned(),
            ]
        }
    }

    /// A compositor its login started as a service is seated in the session the
    /// service carries; one in a terminal's scope carries none and is not.
    #[test]
    fn service_compositor_has_its_login() {
        let dir = std::env::temp_dir().join(format!("seat-service-{}", std::process::id()));
        let (mut daemon, address) =
            crate::test_bus::activating(&dir, "org.example.Unused").expect("dbus-daemon");
        let _logind = zbus::blocking::connection::Builder::address(address.as_str())
            .expect("an address")
            .name("org.freedesktop.login1")
            .expect("a name")
            .serve_at("/org/freedesktop/login1", ScopelessLogind)
            .expect("the manager")
            .serve_at(SESSION, Session)
            .expect("the session")
            .build()
            .expect("the stand-in logind");
        let _systemd = zbus::blocking::connection::Builder::address(address.as_str())
            .expect("an address")
            .name("org.freedesktop.systemd1")
            .expect("a name")
            .serve_at("/org/freedesktop/systemd1", Manager)
            .expect("the manager")
            .serve_at(SERVICE, Service)
            .expect("the service")
            .build()
            .expect("the stand-in systemd");
        let answers = zbus::block_on(async {
            let bus = zbus::connection::Builder::address(address.as_str())?
                .build()
                .await?;
            let seated = seated_session(&bus, &bus, IN_SERVICE).await;
            let hidden = seated_session(&bus, &bus, IN_SCOPE).await;
            zbus::Result::Ok((seated, hidden))
        });
        let _ = daemon.kill();
        let _ = daemon.wait();
        let _ = std::fs::remove_dir_all(&dir);
        let (seated, hidden) = answers.expect("the bus answered");
        assert_eq!(seated.expect("the service's login").as_str(), SESSION);
        assert!(hidden.is_err(), "{hidden:?}");
    }
}
