//! Runner containment (P2): Linux, cgroup v2, a separate OS identity.
//!
//! The boundary protects the service from its runner. Each job runs as an
//! unprivileged account, with no capabilities, no inherited descriptors, and
//! in its own cgroup, which carries the memory and process limits and kills
//! the whole tree at once.
//!
//! [`Containment::establish`] fails closed: it checks the deployment, then
//! proves it at runtime by spawning through the same path as a job. Anything
//! it cannot prove refuses the start. There is no degraded mode.
//!
//! With `network_denied`, the runner's traffic is refused too. The launcher
//! installs that rule, as root: the service cannot read or change it, so it
//! proves the effect instead, at startup and before each job. The runner is
//! also *sealed*: a system call filter refuses it every new socket, of any
//! family, so no local service is in reach either, whatever its permissions.
//!
//! A sealed runner can still use a model server. The service opens one
//! connection to the server's Unix socket, checks who answers, and hands it
//! over: the runner holds that connection and can open no other.
//!
//! The launcher gives the service a private view of the host, which runners
//! inherit. [`Containment::establish`] refuses to start if it sees more.
//!
//! **Not provided:** CPU or disk limits, isolation between the jobs of one
//! model server, and protection of the host from the service. See
//! `docs/runbooks/PROVIDER_CONTAINMENT_LINUX.md`. On any other platform,
//! [`Containment::establish`] refuses.

use std::path::PathBuf;

/// What a provider asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContainmentConfig {
    /// The account a runner runs as. Not root, not the service's.
    pub runner_uid: u32,
    /// Its group, and the only one it holds.
    pub runner_gid: u32,
    /// The delegated cgroup. The service itself sits in its `service` child.
    pub cgroup_root: PathBuf,
    /// Ceiling on a job's memory, whatever its spec declares.
    pub max_memory_mib: u64,
    /// Processes and threads in one job.
    pub max_pids: u64,
    /// Key files: owned by the service, nothing for group or other.
    pub secret_files: Vec<PathBuf>,
    /// State and artifact directories: same rule.
    pub private_dirs: Vec<PathBuf>,
    /// Parent of the job directories: the service's, group `runner_gid`, 2750.
    pub work_dir: PathBuf,
    /// Further paths a runner must not read. Only the runtime probe checks
    /// them, so they need not belong to the service.
    pub denied_paths: Vec<PathBuf>,
    /// Whether the runner must have no network.
    pub network_denied: bool,
    /// The model servers a runner may be connected to.
    pub model_sockets: Vec<PathBuf>,
    /// The account they run as. Not root, the service's or the runner's.
    pub model_uid: Option<u32>,
    /// What else the private view must hold: programs and configuration.
    pub expected_paths: Vec<PathBuf>,
}

/// The variable that names a runner's connection to its model server: the
/// number of an open descriptor.
pub const MODEL_FD_VARIABLE: &str = "MBONGO_MODEL_FD";

/// Why isolation was refused. Holds no file content.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("ISOLATION_REFUSED={code}: {detail}")]
pub struct ContainmentError {
    /// Stable, for tests and operators.
    pub code: &'static str,
    /// What was found.
    pub detail: String,
}

/// Proof that [`Containment::establish`] passed. Only it can make one, so a
/// service cannot declare isolation it did not establish.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ContainmentProof {
    network_denied: bool,
}

impl ContainmentProof {
    /// Whether the runner's network was proven denied.
    pub fn network_denied(self) -> bool {
        self.network_denied
    }
}

#[cfg(target_os = "linux")]
pub use linux::{Containment, JobCgroup, ModelConnection};
#[cfg(not(target_os = "linux"))]
pub use other::{Containment, JobCgroup, ModelConnection};

#[cfg(not(target_os = "linux"))]
mod other {
    use std::io;
    use std::path::Path;
    use std::process::Command;

    use super::{ContainmentConfig, ContainmentError, ContainmentProof};

    /// Cannot exist here: [`Containment::establish`] always refuses.
    #[derive(Debug)]
    pub enum Containment {}

    /// Cannot exist here.
    #[derive(Debug)]
    pub enum ModelConnection {}

    /// Cannot exist here.
    #[derive(Debug)]
    pub enum JobCgroup {}

    impl Containment {
        /// Always refuses: no isolation is claimed on this platform.
        pub fn establish(_config: ContainmentConfig) -> Result<Self, ContainmentError> {
            Err(ContainmentError {
                code: "UNSUPPORTED_PLATFORM",
                detail: "runner containment is Linux only".to_owned(),
            })
        }

        /// Unreachable.
        pub fn proof(&self) -> ContainmentProof {
            match *self {}
        }

        /// Unreachable.
        pub fn swept(&self) -> usize {
            match *self {}
        }

        /// Unreachable.
        pub fn probed_paths(&self) -> usize {
            match *self {}
        }

        /// Unreachable.
        pub fn job(&self, _max_memory_mib: u64, _label: &str) -> io::Result<JobCgroup> {
            match *self {}
        }

        /// Unreachable.
        pub fn connect_model(&self, _socket: &Path) -> io::Result<ModelConnection> {
            match *self {}
        }

        /// Unreachable.
        pub fn stop(&self) -> usize {
            match *self {}
        }
    }

    impl JobCgroup {
        /// Unreachable.
        pub fn confine(&self, _command: &mut Command, _model: Option<&ModelConnection>) {
            match *self {}
        }

        /// Unreachable.
        pub fn kill(&self) {
            match *self {}
        }
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use std::ffi::OsString;
    use std::fs::{self, File, OpenOptions};
    use std::io;
    use std::net::{SocketAddr, TcpListener};
    use std::os::fd::AsRawFd;
    use std::os::raw::{c_int, c_long, c_ulong};
    use std::os::unix::fs::{FileTypeExt, MetadataExt};
    use std::os::unix::net::UnixStream;
    use std::os::unix::process::{CommandExt, ExitStatusExt};
    use std::path::{Path, PathBuf};
    use std::process::{Command, Output, Stdio};
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use super::{ContainmentConfig, ContainmentError, ContainmentProof, MODEL_FD_VARIABLE};

    const CGROUP_MOUNT: &str = "/sys/fs/cgroup";
    const JOB_PREFIX: &str = "job-";
    const PROBE_MEMORY_MIB: u64 = 64;
    const REAP_TIMEOUT: Duration = Duration::from_secs(5);
    const PROBE_SETTLE: Duration = Duration::from_millis(200);
    const PROBE_CONNECT_TIMEOUT: Duration = Duration::from_secs(3);
    /// What the network probe exits with when it could not connect.
    const NO_CONNECTION: i32 = 7;
    const SIGKILL: i32 = 9;

    const PR_SET_NO_NEW_PRIVS: c_int = 38;
    const LINUX_CAPABILITY_VERSION_3: u32 = 0x2008_0522;
    const F_SETFD: c_int = 2;
    /// The same on every architecture.
    const SYS_CLOSE_RANGE: c_long = 436;
    const CLOSE_RANGE_CLOEXEC: c_ulong = 4;
    const FIRST_UNSHARED_FD: c_ulong = 3;
    const LAST_FD: c_ulong = 0xFFFF_FFFF;

    const SOL_SOCKET: c_int = 1;
    const SO_PEERCRED: c_int = 17;
    const AF_UNIX: c_int = 1;
    const AF_INET: c_int = 2;
    const SOCK_STREAM: c_int = 1;

    const PR_SET_SECCOMP: c_int = 22;
    const SECCOMP_MODE_FILTER: c_ulong = 2;
    #[cfg(target_arch = "x86_64")]
    const ARCHITECTURE: u32 = 0xC000_003E;
    #[cfg(target_arch = "x86_64")]
    const REFUSED_CALLS: [u32; 3] = [41, 42, 425];
    #[cfg(target_arch = "aarch64")]
    const ARCHITECTURE: u32 = 0xC000_00B7;
    /// `socket`, `connect`, and `io_uring_setup`, whose rings do both.
    #[cfg(target_arch = "aarch64")]
    const REFUSED_CALLS: [u32; 3] = [198, 203, 425];
    /// No filter is written for it: nothing is sealed, so nothing may start.
    #[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
    const ARCHITECTURE: u32 = 0;
    #[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
    const REFUSED_CALLS: [u32; 3] = [0; 3];

    #[repr(C)]
    struct FilterStep {
        code: u16,
        if_true: u8,
        if_false: u8,
        value: u32,
    }

    #[repr(C)]
    struct FilterProgram {
        length: u16,
        steps: *const FilterStep,
    }

    const fn step(code: u16, if_true: u8, if_false: u8, value: u32) -> FilterStep {
        FilterStep {
            code,
            if_true,
            if_false,
            value,
        }
    }

    const LOAD: u16 = 0x20;
    const JUMP_EQUAL: u16 = 0x15;
    const JUMP_AT_LEAST: u16 = 0x35;
    const RETURN: u16 = 0x06;
    const KILL_PROCESS: u32 = 0x8000_0000;
    const ALLOW: u32 = 0x7FFF_0000;
    /// `SECCOMP_RET_ERRNO` with `EACCES`.
    const REFUSE: u32 = 0x0005_000D;
    /// Calls of the x32 interface, which have numbers of their own.
    const X32_BIT: u32 = 0x4000_0000;

    const SEAL_STEPS: u16 = 10;

    /// The seal. A call made through another architecture's table, where the
    /// numbers differ, ends the process.
    static SEAL: [FilterStep; SEAL_STEPS as usize] = [
        step(LOAD, 0, 0, 4),
        step(JUMP_EQUAL, 1, 0, ARCHITECTURE),
        step(RETURN, 0, 0, KILL_PROCESS),
        step(LOAD, 0, 0, 0),
        step(JUMP_AT_LEAST, 4, 0, X32_BIT),
        step(JUMP_EQUAL, 3, 0, REFUSED_CALLS[0]),
        step(JUMP_EQUAL, 2, 0, REFUSED_CALLS[1]),
        step(JUMP_EQUAL, 1, 0, REFUSED_CALLS[2]),
        step(RETURN, 0, 0, ALLOW),
        step(RETURN, 0, 0, REFUSE),
    ];

    #[repr(C)]
    struct CapHeader {
        version: u32,
        pid: c_int,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct CapData {
        effective: u32,
        permitted: u32,
        inheritable: u32,
    }

    extern "C" {
        fn getuid() -> u32;
        fn getgid() -> u32;
        fn write(fd: c_int, buffer: *const u8, count: usize) -> isize;
        fn setgroups(size: usize, list: *const u32) -> c_int;
        fn setsid() -> c_int;
        fn umask(mask: u32) -> u32;
        fn prctl(option: c_int, ...) -> c_int;
        fn capset(header: *mut CapHeader, data: *const CapData) -> c_int;
        fn fcntl(fd: c_int, command: c_int, ...) -> c_int;
        fn syscall(number: c_long, ...) -> c_long;
        fn socket(domain: c_int, kind: c_int, protocol: c_int) -> c_int;
        fn getsockopt(
            fd: c_int,
            level: c_int,
            name: c_int,
            value: *mut Credentials,
            length: *mut u32,
        ) -> c_int;
    }

    #[repr(C)]
    #[derive(Default)]
    struct Credentials {
        pid: c_int,
        uid: u32,
        gid: u32,
    }

    /// The account at the other end of a connection.
    fn peer(stream: &UnixStream) -> io::Result<u32> {
        let mut credentials = Credentials::default();
        let mut length = 12;
        // SAFETY: both pointers are valid for the call, and `length` is the
        // size of `struct ucred`.
        checked(
            unsafe {
                getsockopt(
                    stream.as_raw_fd(),
                    SOL_SOCKET,
                    SO_PEERCRED,
                    &raw mut credentials,
                    &raw mut length,
                )
            } == 0,
        )?;
        Ok(credentials.uid)
    }

    /// An open connection to a model server, for one job.
    #[derive(Debug)]
    pub struct ModelConnection(UnixStream);

    fn checked(ok: bool) -> io::Result<()> {
        if ok {
            Ok(())
        } else {
            Err(io::Error::last_os_error())
        }
    }

    /// Between fork and exec, after `setuid`: joins the job's cgroup, then
    /// gives up everything the service holds. Runs in a forked copy of a
    /// threaded process, so it only makes system calls and never allocates.
    ///
    /// `kept` is the one descriptor that survives exec, if there is one.
    fn enter(cgroup_procs: c_int, kept: Option<c_int>, sealed: bool) -> io::Result<()> {
        let mut header = CapHeader {
            version: LINUX_CAPABILITY_VERSION_3,
            pid: 0,
        };
        let nothing = [CapData {
            effective: 0,
            permitted: 0,
            inheritable: 0,
        }; 2];
        // SAFETY: each call gets valid pointers for its duration. `0` written
        // to `cgroup.procs` means the calling process; the permission check
        // uses the credentials the descriptor was opened with. Clearing the
        // permitted and inheritable sets clears the ambient set too.
        unsafe {
            checked(write(cgroup_procs, b"0".as_ptr(), 1) == 1)?;
            // Out of the service's session, and away from its terminal.
            checked(setsid() != -1)?;
            checked(setgroups(0, std::ptr::null()) == 0)?;
            checked(
                prctl(
                    PR_SET_NO_NEW_PRIVS,
                    1 as c_ulong,
                    0 as c_ulong,
                    0 as c_ulong,
                    0 as c_ulong,
                ) == 0,
            )?;
            checked(capset(&raw mut header, nothing.as_ptr()) == 0)?;
            // Whatever opened a descriptor, and however: none survives exec.
            checked(
                syscall(
                    SYS_CLOSE_RANGE,
                    FIRST_UNSHARED_FD,
                    LAST_FD,
                    CLOSE_RANGE_CLOEXEC,
                ) == 0,
            )?;
            if let Some(fd) = kept {
                checked(fcntl(fd, F_SETFD, 0 as c_int) == 0)?;
            }
            if sealed {
                let program = FilterProgram {
                    length: SEAL_STEPS,
                    steps: SEAL.as_ptr(),
                };
                // Needs `no_new_privs`, set above. Every descendant has it too.
                checked(
                    prctl(
                        PR_SET_SECCOMP,
                        SECCOMP_MODE_FILTER,
                        &raw const program,
                        0 as c_ulong,
                        0 as c_ulong,
                    ) == 0,
                )?;
            }
        }
        Ok(())
    }

    /// In the same place as a runner's program would start: no socket can be made.
    fn cannot_open_sockets() -> io::Result<()> {
        for family in [AF_UNIX, AF_INET] {
            // SAFETY: takes no pointer.
            checked(unsafe { socket(family, SOCK_STREAM, 0) } == -1)?;
        }
        Ok(())
    }

    /// Kills everything in a cgroup and removes it. `false` if it stayed.
    fn reap(path: &Path) -> bool {
        let _ = fs::write(path.join("cgroup.kill"), "1");
        let started = Instant::now();
        loop {
            match fs::remove_dir(path) {
                Ok(()) => return true,
                Err(e) if e.kind() == io::ErrorKind::NotFound => return true,
                // Busy until the last process has exited.
                Err(_) if started.elapsed() < REAP_TIMEOUT => {
                    std::thread::sleep(Duration::from_millis(5));
                }
                Err(e) => {
                    log::error!("containment: a job cgroup stayed: {}", e.kind());
                    return false;
                }
            }
        }
    }

    fn refuse(code: &'static str, detail: impl Into<String>) -> ContainmentError {
        ContainmentError {
            code,
            detail: detail.into(),
        }
    }

    /// One job's cgroup. Dropping it kills what is left inside and removes it.
    #[derive(Debug)]
    pub struct JobCgroup {
        path: PathBuf,
        procs: File,
        uid: u32,
        gid: u32,
        closed: Arc<AtomicBool>,
        label: String,
        sealed: bool,
    }

    impl JobCgroup {
        /// Makes `command` start inside this cgroup, as the runner, with no
        /// capabilities, no inherited descriptors, and no way to open a socket
        /// when the network is denied. `model` is the exception: an open
        /// connection, whose number the runner finds in `MBONGO_MODEL_FD`. It
        /// must outlive the spawn.
        pub fn confine(&self, command: &mut Command, model: Option<&ModelConnection>) {
            let kept = model.map(|m| m.0.as_raw_fd());
            if let Some(fd) = kept {
                command.env(MODEL_FD_VARIABLE, fd.to_string());
            }
            self.start_inside(command, kept, self.sealed);
        }

        fn start_inside(&self, command: &mut Command, kept: Option<c_int>, sealed: bool) {
            let procs = self.procs.as_raw_fd();
            command.uid(self.uid).gid(self.gid);
            // SAFETY: `enter` is safe to call between fork and exec. `procs`
            // stays open for as long as `self`, which outlives the spawn.
            unsafe {
                command.pre_exec(move || enter(procs, kept, sealed));
            }
        }

        /// Kills every process in the job, however it detached itself.
        pub fn kill(&self) {
            if let Err(e) = fs::write(self.path.join("cgroup.kill"), "1") {
                log::error!("containment: cgroup.kill: {}", e.kind());
            }
        }
    }

    impl Drop for JobCgroup {
        fn drop(&mut self) {
            // The client sees `JOB_RUNTIME_FAILED`: the cause stays here.
            let events = fs::read_to_string(self.path.join("memory.events")).unwrap_or_default();
            let kills = events.lines().find_map(|l| l.strip_prefix("oom_kill "));
            if let Some(kills) = kills.filter(|k| *k != "0") {
                log::warn!(
                    "containment: job {}: memory limit reached, {kills} process(es) killed",
                    self.label
                );
            }
            if !reap(&self.path) {
                self.closed.store(true, Ordering::SeqCst);
            }
        }
    }

    /// Runner containment, proven at startup.
    #[derive(Debug)]
    pub struct Containment {
        config: ContainmentConfig,
        next_job: AtomicU64,
        swept: usize,
        probed_paths: usize,
        proof: ContainmentProof,
        /// No further job: the service is stopping, or a job's processes could
        /// not be killed and nothing else may run beside them.
        closed: Arc<AtomicBool>,
    }

    fn check_identity(
        config: &ContainmentConfig,
        uid: u32,
        gid: u32,
    ) -> Result<(), ContainmentError> {
        if uid == 0 {
            return Err(refuse(
                "SERVICE_IDENTITY",
                "the service must not run as root",
            ));
        }
        if config.runner_uid == 0 || config.runner_gid == 0 {
            return Err(refuse("RUNNER_IDENTITY", "the runner must not be root"));
        }
        if config.runner_uid == uid || config.runner_gid == gid {
            return Err(refuse(
                "RUNNER_IDENTITY",
                "the runner must not share the service's identity",
            ));
        }
        if config.network_denied && ARCHITECTURE == 0 {
            return Err(refuse("UNSUPPORTED_PLATFORM", "no seal for this processor"));
        }
        if config.model_sockets.is_empty() {
            return Ok(());
        }
        if !config.network_denied {
            return Err(refuse(
                "MODEL_SOCKET",
                "a model socket needs the network denied",
            ));
        }
        match config.model_uid {
            Some(model) if model != 0 && model != uid && model != config.runner_uid => Ok(()),
            _ => Err(refuse(
                "MODEL_SOCKET",
                "the model server needs an account of its own",
            )),
        }
    }

    fn check_cgroup(config: &ContainmentConfig, uid: u32) -> Result<(), ContainmentError> {
        let unavailable = |detail: &str| refuse("CGROUP_UNAVAILABLE", detail);
        let root = &config.cgroup_root;
        let read = |name: &str| {
            fs::read_to_string(root.join(name))
                .map_err(|e| unavailable(&format!("{name}: {:?}", e.kind())))
        };
        let (controllers, enabled) = (read("cgroup.controllers")?, read("cgroup.subtree_control")?);
        for name in ["memory", "pids"] {
            if !controllers.split_whitespace().any(|c| c == name)
                || !enabled.split_whitespace().any(|c| c == name)
            {
                return Err(unavailable(&format!("controller {name} is not delegated")));
            }
        }
        for name in ["cgroup.kill", "memory.swap.max"] {
            if !root.join(name).exists() {
                return Err(unavailable(&format!("{name} is missing")));
            }
        }
        if fs::metadata(root).map_err(|e| unavailable(&format!("{:?}", e.kind())))?.uid() != uid {
            return Err(unavailable("the cgroup is not delegated to the service"));
        }
        let own = fs::read_to_string("/proc/self/cgroup").unwrap_or_default();
        let own = own.lines().find_map(|l| l.strip_prefix("0::"));
        let own = own.map(|p| Path::new(CGROUP_MOUNT).join(p.trim_start_matches('/')));
        if own.as_deref() != Some(root.join("service").as_path()) {
            return Err(unavailable(
                "the service is not in the delegated service cgroup",
            ));
        }
        Ok(())
    }

    /// Whoever can write to a parent can replace what sits under it, whatever
    /// its own mode. A sticky directory only lets owners do that.
    fn check_parents(path: &Path, uid: u32) -> Result<(), ContainmentError> {
        let wrong = |detail: String| refuse("PROTECTED_PATH", detail);
        let real = fs::canonicalize(path)
            .map_err(|e| wrong(format!("{}: {:?}", path.display(), e.kind())))?;
        for parent in real.ancestors().skip(1) {
            let meta = fs::metadata(parent)
                .map_err(|e| wrong(format!("{}: {:?}", parent.display(), e.kind())))?;
            let open = meta.mode() & 0o022 != 0 && meta.mode() & 0o1000 == 0;
            if open || (meta.uid() != uid && meta.uid() != 0) {
                return Err(wrong(format!(
                    "{}: owner {} mode {:o}",
                    parent.display(),
                    meta.uid(),
                    meta.mode() & 0o7777
                )));
            }
        }
        Ok(())
    }

    fn check_paths(config: &ContainmentConfig, uid: u32) -> Result<(), ContainmentError> {
        let private = |path: &Path, directory: bool| {
            let shown = path.display();
            let meta = fs::symlink_metadata(path)
                .map_err(|e| refuse("PROTECTED_PATH", format!("{shown}: {:?}", e.kind())))?;
            if meta.is_dir() != directory
                || (!directory && !meta.is_file())
                || meta.uid() != uid
                || meta.mode() & 0o077 != 0
            {
                return Err(refuse(
                    "PROTECTED_PATH",
                    format!(
                        "{shown}: owner {} mode {:o}",
                        meta.uid(),
                        meta.mode() & 0o7777
                    ),
                ));
            }
            check_parents(path, uid)
        };
        for file in &config.secret_files {
            private(file, false)?;
        }
        for dir in &config.private_dirs {
            private(dir, true)?;
        }
        let meta = fs::metadata(&config.work_dir)
            .map_err(|e| refuse("WORK_DIR", format!("{:?}", e.kind())))?;
        if !meta.is_dir()
            || meta.uid() != uid
            || meta.gid() != config.runner_gid
            || meta.mode() & 0o7777 != 0o2750
        {
            return Err(refuse(
                "WORK_DIR",
                format!("group {} mode {:o}", meta.gid(), meta.mode() & 0o7777),
            ));
        }
        check_parents(&config.work_dir, uid)
    }

    /// The socket is the model account's, and closed to every account that is
    /// neither its owner nor in its group.
    fn check_model_socket(path: &Path, model_uid: u32) -> Result<(), ContainmentError> {
        let wrong =
            |detail: String| refuse("MODEL_SOCKET", format!("{}: {detail}", path.display()));
        let meta = fs::symlink_metadata(path).map_err(|e| wrong(format!("{:?}", e.kind())))?;
        if !meta.file_type().is_socket() || meta.uid() != model_uid || meta.mode() & 0o007 != 0 {
            return Err(wrong(format!(
                "owner {} mode {:o}",
                meta.uid(),
                meta.mode() & 0o7777
            )));
        }
        check_parents(path, model_uid).map_err(|e| wrong(e.detail))
    }

    /// Where a host keeps its services, its users and what anyone may write.
    /// In the private view, each holds nothing but the way to a path this
    /// deployment names.
    const HOST_DIRECTORIES: [&str; 7] =
        ["/run", "/tmp", "/var", "/home", "/root", "/mnt", "/dev/shm"];

    fn check_view(config: &ContainmentConfig) -> Result<(), ContainmentError> {
        let known: Vec<&Path> = config
            .secret_files
            .iter()
            .chain(&config.private_dirs)
            .chain(&config.model_sockets)
            .chain(&config.expected_paths)
            .chain([&config.work_dir, &config.cgroup_root])
            .map(PathBuf::as_path)
            .collect();
        for dir in HOST_DIRECTORIES {
            let entries = match fs::read_dir(dir) {
                Ok(entries) => entries,
                Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
                Err(e) => return Err(refuse("HOST_VIEW", format!("{dir}: {:?}", e.kind()))),
            };
            for entry in entries.filter_map(Result::ok) {
                let path = entry.path();
                if !known.iter().any(|k| k.starts_with(&path)) {
                    return Err(refuse(
                        "HOST_VIEW",
                        format!("{} is visible: start it with the launcher", path.display()),
                    ));
                }
            }
        }
        Ok(())
    }

    fn job_entries(dir: &Path) -> Result<Vec<PathBuf>, ContainmentError> {
        let entries = fs::read_dir(dir)
            .map_err(|e| refuse("CGROUP_UNAVAILABLE", format!("{:?}", e.kind())))?;
        Ok(entries
            .filter_map(Result::ok)
            .filter(|e| e.file_name().to_string_lossy().starts_with(JOB_PREFIX))
            .map(|e| e.path())
            .collect())
    }

    /// Kills what a crash left. Called with the state lock held, so these jobs
    /// are never another service's, and before the path checks, so a start
    /// refused for its paths leaves no runner alive.
    fn sweep_jobs(config: &ContainmentConfig) -> Result<usize, ContainmentError> {
        let groups = job_entries(&config.cgroup_root)?;
        for group in &groups {
            if !reap(group) {
                return Err(refuse(
                    "CGROUP_UNAVAILABLE",
                    "a leftover job cannot be killed",
                ));
            }
        }
        Ok(groups.len())
    }

    fn sweep_job_dirs(config: &ContainmentConfig) -> Result<(), ContainmentError> {
        for dir in job_entries(&config.work_dir)? {
            fs::remove_dir_all(dir).map_err(|e| refuse("WORK_DIR", format!("{:?}", e.kind())))?;
        }
        Ok(())
    }

    /// The runner's account belongs to the runner alone. Run after the sweep, so
    /// that anything still under it is not one of this service's jobs. A `/proc`
    /// mounted with `hidepid` hides other accounts from this check.
    fn check_runner_account(config: &ContainmentConfig) -> Result<(), ContainmentError> {
        let entries = fs::read_dir("/proc")
            .map_err(|e| refuse("RUNNER_UID_SHARED", format!("/proc: {:?}", e.kind())))?;
        for entry in entries.filter_map(Result::ok) {
            let name = entry.file_name();
            let is_process = name.to_string_lossy().bytes().all(|b| b.is_ascii_digit());
            let running_as_runner = is_process
                && entry.metadata().is_ok_and(|m| m.uid() == config.runner_uid)
                // A zombie has no command line, and is already gone.
                && fs::read(entry.path().join("cmdline")).is_ok_and(|c| !c.is_empty());
            if running_as_runner {
                return Err(refuse(
                    "RUNNER_UID_SHARED",
                    format!("process {} runs as the runner", name.to_string_lossy()),
                ));
            }
        }
        Ok(())
    }

    /// Connects, in a shell both identities can run. Reports with its status
    /// that it ran and could not connect, so that a failure to run is not read
    /// as a denial.
    fn connect_script(target: SocketAddr) -> String {
        format!(
            "if (exec 3<>/dev/tcp/{}/{}) 2>/dev/null; then exit 0; else exit {NO_CONNECTION}; fi",
            target.ip(),
            target.port()
        )
    }

    fn connection_arrived(listener: &TcpListener, wait: Duration) -> bool {
        let started = Instant::now();
        loop {
            if listener.accept().is_ok() {
                return true;
            }
            if started.elapsed() >= wait {
                return false;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn field<'a>(status: &'a str, name: &str) -> Option<&'a str> {
        status
            .lines()
            .find_map(|l| l.strip_prefix(name)?.strip_prefix(':'))
            .map(str::trim)
    }

    impl Containment {
        /// Checks the deployment and proves it, or refuses. Sweeps what a
        /// crash left, so call it with the state lock held.
        pub fn establish(config: ContainmentConfig) -> Result<Self, ContainmentError> {
            // SAFETY: neither call touches memory, and neither can fail.
            let (uid, gid) = unsafe { (getuid(), getgid()) };
            check_identity(&config, uid, gid)?;
            check_cgroup(&config, uid)?;
            let swept = sweep_jobs(&config)?;
            check_runner_account(&config)?;
            check_paths(&config, uid)?;
            sweep_job_dirs(&config)?;
            // Job directories: read-only for the runner's group, whatever
            // umask the service was started with.
            // SAFETY: touches no memory and cannot fail.
            unsafe {
                umask(0o027);
            }
            let config_network = config.network_denied;
            let mut containment = Self {
                config,
                next_job: AtomicU64::new(0),
                swept,
                probed_paths: 0,
                proof: ContainmentProof {
                    network_denied: config_network,
                },
                closed: Arc::new(AtomicBool::new(false)),
            };
            containment.probe_identity()?;
            containment.probe_descriptors()?;
            containment.probed_paths = containment.probe_denied()?;
            containment.probe_kill()?;
            containment.probe_network()?;
            containment.probe_seal()?;
            containment.probe_models()?;
            check_view(&containment.config)?;
            containment.probe_writable()?;
            Ok(containment)
        }

        /// That this containment was established.
        pub fn proof(&self) -> ContainmentProof {
            self.proof
        }

        /// Leftover jobs killed at startup.
        pub fn swept(&self) -> usize {
            self.swept
        }

        /// Paths the runtime probe found unreadable.
        pub fn probed_paths(&self) -> usize {
            self.probed_paths
        }

        /// Opens a job's connection to its model server, whose account is
        /// checked each time: the server restarts while this service runs.
        pub fn connect_model(&self, socket: &Path) -> io::Result<ModelConnection> {
            if !self.config.model_sockets.iter().any(|s| s == socket) {
                return Err(io::Error::from(io::ErrorKind::PermissionDenied));
            }
            let stream = UnixStream::connect(socket)?;
            if Some(peer(&stream)?) != self.config.model_uid {
                log::error!("containment: MODEL_SOCKET: another account answers");
                return Err(io::Error::from(io::ErrorKind::PermissionDenied));
            }
            Ok(ModelConnection(stream))
        }

        /// A cgroup for one job, once its network policy is proven to still
        /// hold. A policy lost after startup stops every further job, until a
        /// restart proves it again. A policy lost during a job is not seen.
        ///
        /// `max_memory_mib` comes from the job spec, so the provider's ceiling
        /// caps it. `label` names the job in the log.
        pub fn job(&self, max_memory_mib: u64, label: &str) -> io::Result<JobCgroup> {
            if !self.closed.load(Ordering::SeqCst) {
                if let Err(e) = self.probe_network() {
                    log::error!("containment: NETWORK_POLICY_LOST: {e}");
                    self.closed.store(true, Ordering::SeqCst);
                }
            }
            self.cgroup(max_memory_mib, label)
        }

        fn cgroup(&self, max_memory_mib: u64, label: &str) -> io::Result<JobCgroup> {
            let n = self.next_job.fetch_add(1, Ordering::SeqCst);
            let path = self.config.cgroup_root.join(format!("{JOB_PREFIX}{n}"));
            fs::create_dir(&path)?;
            let opened = OpenOptions::new().write(true).open(path.join("cgroup.procs"));
            let group = match opened {
                Ok(procs) => JobCgroup {
                    path,
                    procs,
                    uid: self.config.runner_uid,
                    gid: self.config.runner_gid,
                    closed: Arc::clone(&self.closed),
                    label: label.to_owned(),
                    sealed: self.config.network_denied,
                },
                Err(e) => {
                    reap(&path);
                    return Err(e);
                }
            };
            // After the cgroup exists: `stop` then sees it, or this sees `stop`.
            if self.closed.load(Ordering::SeqCst) {
                return Err(io::Error::from(io::ErrorKind::Other));
            }
            let bytes = max_memory_mib
                .min(self.config.max_memory_mib)
                .checked_mul(1 << 20)
                .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?;
            fs::write(group.path.join("memory.max"), bytes.to_string())?;
            fs::write(group.path.join("memory.swap.max"), "0")?;
            // One process over the limit takes the whole job with it.
            fs::write(group.path.join("memory.oom.group"), "1")?;
            fs::write(
                group.path.join("pids.max"),
                self.config.max_pids.to_string(),
            )?;
            Ok(group)
        }

        /// For a service that is stopping: no further job, and every running
        /// one is killed with its descendants. Returns how many there were.
        pub fn stop(&self) -> usize {
            self.closed.store(true, Ordering::SeqCst);
            let groups = job_entries(&self.config.cgroup_root).unwrap_or_default();
            for group in &groups {
                reap(group);
            }
            groups.len()
        }

        fn probe(
            &self,
            program: &str,
            args: &[OsString],
        ) -> Result<(JobCgroup, Output), ContainmentError> {
            let group = self
                .cgroup(PROBE_MEMORY_MIB, "probe")
                .map_err(|e| refuse("CGROUP_UNAVAILABLE", format!("job cgroup: {:?}", e.kind())))?;
            let mut command = Command::new(program);
            command.args(args).env_clear().current_dir("/").stdin(Stdio::null());
            group.confine(&mut command, None);
            let output = command
                .output()
                .map_err(|e| refuse("SPAWN_DENIED", format!("{program}: {:?}", e.kind())))?;
            Ok((group, output))
        }

        /// A contained process reports what it actually is.
        fn probe_identity(&self) -> Result<(), ContainmentError> {
            let args = ["/proc/self/status", "/proc/self/cgroup"].map(OsString::from);
            let (group, output) = self.probe("/bin/cat", &args)?;
            let text = String::from_utf8_lossy(&output.stdout);
            let wrong = |what: &str| refuse("PROBE_IDENTITY", what);
            let ids = |name: &str, id: u32| {
                let id = id.to_string();
                let values: Vec<&str> =
                    field(&text, name).unwrap_or_default().split_whitespace().collect();
                values.len() == 4 && values.iter().all(|v| *v == id)
            };
            if !output.status.success() {
                return Err(wrong("the probe did not run"));
            }
            if !ids("Uid", self.config.runner_uid) || !ids("Gid", self.config.runner_gid) {
                return Err(wrong("wrong uid or gid"));
            }
            if field(&text, "Groups") != Some("") {
                return Err(wrong("supplementary groups remain"));
            }
            for name in ["CapInh", "CapPrm", "CapEff", "CapAmb"] {
                if field(&text, name) != Some("0000000000000000") {
                    return Err(wrong("capabilities remain"));
                }
            }
            if field(&text, "NoNewPrivs") != Some("1") {
                return Err(wrong("no_new_privs is not set"));
            }
            let own = group.path.file_name().unwrap_or_default().to_string_lossy();
            if !text.lines().any(|l| l.starts_with("0::") && l.ends_with(&format!("/{own}"))) {
                return Err(wrong("not in the job cgroup"));
            }
            let expected = (PROBE_MEMORY_MIB.min(self.config.max_memory_mib) << 20).to_string();
            let applied = fs::read_to_string(group.path.join("memory.max")).unwrap_or_default();
            if applied.trim() != expected {
                return Err(wrong("the memory limit was not applied"));
            }
            Ok(())
        }

        /// A descriptor left inheritable on purpose must not arrive.
        fn probe_descriptors(&self) -> Result<(), ContainmentError> {
            let canary = File::open("/dev/null")
                .map_err(|e| refuse("PROBE_DESCRIPTORS", format!("{:?}", e.kind())))?;
            // SAFETY: clears the flags of a descriptor this function owns.
            checked(unsafe { fcntl(canary.as_raw_fd(), F_SETFD, 0 as c_int) } == 0)
                .map_err(|e| refuse("PROBE_DESCRIPTORS", format!("{:?}", e.kind())))?;
            let (_group, output) = self.probe("/bin/ls", &[OsString::from("/proc/self/fd")])?;
            let text = String::from_utf8_lossy(&output.stdout);
            let found: Vec<&str> = text.split_whitespace().collect();
            // 0 to 2, and the directory `ls` is reading.
            if !output.status.success() || found != ["0", "1", "2", "3"] {
                return Err(refuse("PROBE_DESCRIPTORS", format!("{found:?}")));
            }
            Ok(())
        }

        /// The runner tries every protected path. Each must fail with a
        /// permission error: a missing file proves nothing, and refuses too.
        /// What it read is never kept or shown.
        fn probe_denied(&self) -> Result<usize, ContainmentError> {
            let pid = std::process::id();
            let config = &self.config;
            let targets: Vec<OsString> = config
                .secret_files
                .iter()
                .chain(&config.private_dirs)
                .chain(&config.denied_paths)
                .map(OsString::from)
                .chain([
                    OsString::from(format!("/proc/{pid}/environ")),
                    OsString::from(format!("/proc/{pid}/mem")),
                ])
                .collect();
            let (_group, output) = self.probe("/bin/cat", &targets)?;
            if output.status.success() || !output.stdout.is_empty() {
                return Err(refuse(
                    "PROBE_READABLE",
                    "a runner can read a protected path",
                ));
            }
            let text = String::from_utf8_lossy(&output.stderr);
            let lines = text.lines().count();
            let denied = text.lines().filter(|l| l.ends_with("Permission denied")).count();
            if lines != targets.len() || denied != targets.len() {
                return Err(refuse(
                    "PROBE_INCONCLUSIVE",
                    format!(
                        "{denied} of {} paths denied, {lines} reported",
                        targets.len()
                    ),
                ));
            }
            Ok(targets.len())
        }

        /// The runner cannot reach a loopback listener that the service's own
        /// account can reach through the same command. Loopback only: a policy
        /// changed to let other destinations through is not seen here.
        fn probe_network(&self) -> Result<(), ContainmentError> {
            if !self.config.network_denied {
                return Ok(());
            }
            let mut tested = 0;
            for address in ["127.0.0.1:0", "[::1]:0"] {
                let listener = match TcpListener::bind(address) {
                    Ok(listener) => listener,
                    // A host without IPv6 has no IPv6 to reach.
                    Err(e) if e.kind() == io::ErrorKind::AddrNotAvailable => continue,
                    Err(e) => {
                        return Err(refuse(
                            "NETWORK_PROBE_INCONCLUSIVE",
                            format!("{address}: {:?}", e.kind()),
                        ))
                    }
                };
                self.probe_listener(&listener)?;
                tested += 1;
            }
            if tested == 0 {
                return Err(refuse("NETWORK_PROBE_INCONCLUSIVE", "no loopback address"));
            }
            Ok(())
        }

        fn probe_listener(&self, listener: &TcpListener) -> Result<(), ContainmentError> {
            let inconclusive = |detail: String| refuse("NETWORK_PROBE_INCONCLUSIVE", detail);
            listener
                .set_nonblocking(true)
                .map_err(|e| inconclusive(format!("{:?}", e.kind())))?;
            let target =
                listener.local_addr().map_err(|e| inconclusive(format!("{:?}", e.kind())))?;
            let script = connect_script(target);
            let shell = || {
                let mut command = Command::new("/bin/bash");
                command
                    .args(["-c", &script])
                    .env_clear()
                    .current_dir("/")
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null());
                command
            };
            // The control: reachable, by the same command, for another account.
            let control = shell().status().map_err(|e| inconclusive(format!("{:?}", e.kind())))?;
            if !control.success() || !connection_arrived(listener, PROBE_SETTLE) {
                return Err(inconclusive(format!(
                    "{target}: the control did not connect"
                )));
            }
            let group = self
                .cgroup(PROBE_MEMORY_MIB, "probe")
                .map_err(|e| refuse("CGROUP_UNAVAILABLE", format!("job cgroup: {:?}", e.kind())))?;
            let mut command = shell();
            // Not sealed: this proves the firewall, which must hold alone.
            group.start_inside(&mut command, None, false);
            let mut child = command
                .spawn()
                .map_err(|e| refuse("SPAWN_DENIED", format!("bash: {:?}", e.kind())))?;
            let started = Instant::now();
            let status = loop {
                match child.try_wait() {
                    Ok(Some(status)) => break Some(status),
                    Ok(None) if started.elapsed() < PROBE_CONNECT_TIMEOUT => {
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    // The policy refuses at once: silence proves nothing.
                    _ => {
                        group.kill();
                        let _ = child.wait();
                        break None;
                    }
                }
            };
            if connection_arrived(listener, Duration::ZERO) {
                return Err(refuse(
                    "NETWORK_POLICY_INEFFECTIVE",
                    format!("the runner reached {target}"),
                ));
            }
            match status.map(|s| s.code()) {
                Some(Some(NO_CONNECTION)) => Ok(()),
                Some(Some(0)) => Err(refuse(
                    "NETWORK_POLICY_INEFFECTIVE",
                    format!("the runner reached {target}"),
                )),
                None => Err(inconclusive(format!("{target}: no answer"))),
                Some(other) => Err(inconclusive(format!("{target}: exit {other:?}"))),
            }
        }

        /// A contained process can open no socket, and the kernel says that it
        /// is filtered.
        fn probe_seal(&self) -> Result<(), ContainmentError> {
            if !self.config.network_denied {
                return Ok(());
            }
            let group = self
                .cgroup(PROBE_MEMORY_MIB, "probe")
                .map_err(|e| refuse("CGROUP_UNAVAILABLE", format!("job cgroup: {:?}", e.kind())))?;
            let mut command = Command::new("/bin/cat");
            command
                .arg("/proc/self/status")
                .env_clear()
                .current_dir("/")
                .stdin(Stdio::null());
            group.confine(&mut command, None);
            // SAFETY: makes two system calls and allocates nothing. Runs after
            // `enter`: closures run in the order they were added.
            unsafe {
                command.pre_exec(cannot_open_sockets);
            }
            let output = command
                .output()
                .map_err(|e| refuse("PROBE_SEAL", format!("a socket opened: {:?}", e.kind())))?;
            let text = String::from_utf8_lossy(&output.stdout);
            if !output.status.success() || field(&text, "Seccomp") != Some("2") {
                return Err(refuse("PROBE_SEAL", "the runner is not filtered"));
            }
            Ok(())
        }

        /// Each model server's socket is what the configuration says, and the
        /// expected account answers.
        fn probe_models(&self) -> Result<(), ContainmentError> {
            for socket in &self.config.model_sockets {
                check_model_socket(socket, self.config.model_uid.unwrap_or_default())?;
                self.connect_model(socket).map_err(|e| {
                    refuse(
                        "MODEL_SOCKET",
                        format!("{}: {:?}", socket.display(), e.kind()),
                    )
                })?;
            }
            Ok(())
        }

        /// A contained process finds no place to leave a file.
        fn probe_writable(&self) -> Result<(), ContainmentError> {
            let script = "for d in / /run /tmp /var/tmp /dev /dev/shm /etc; do \
                          if [ -w $d ]; then echo $d; fi; done; echo end";
            let (_group, output) = self.probe("/bin/sh", &["-c", script].map(OsString::from))?;
            if String::from_utf8_lossy(&output.stdout) != "end\n" {
                return Err(refuse(
                    "HOST_VIEW",
                    "the runner can write outside the deployment",
                ));
            }
            Ok(())
        }

        /// `cgroup.kill` reaches a process the service could not signal.
        fn probe_kill(&self) -> Result<(), ContainmentError> {
            let group = self
                .cgroup(PROBE_MEMORY_MIB, "probe")
                .map_err(|e| refuse("CGROUP_UNAVAILABLE", format!("job cgroup: {:?}", e.kind())))?;
            let mut command = Command::new("/bin/sleep");
            command.arg("30").env_clear().current_dir("/").stdin(Stdio::null());
            group.confine(&mut command, None);
            let mut child = command
                .spawn()
                .map_err(|e| refuse("SPAWN_DENIED", format!("sleep: {:?}", e.kind())))?;
            // Long enough to be running, so that the kill is what ends it.
            std::thread::sleep(PROBE_SETTLE);
            group.kill();
            let status =
                child.wait().map_err(|e| refuse("PROBE_KILL", format!("{:?}", e.kind())))?;
            if status.signal() != Some(SIGKILL) {
                return Err(refuse("PROBE_KILL", "the process was not killed"));
            }
            Ok(())
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn reads_a_status_field() {
            let status = "Name:\tcat\nGroups:\t \nNoNewPrivs:\t1\nCapEff:\t0000000000000000\n";
            assert_eq!(field(status, "Groups"), Some(""));
            assert_eq!(field(status, "NoNewPrivs"), Some("1"));
            assert_eq!(field(status, "Missing"), None);
        }
    }
}
