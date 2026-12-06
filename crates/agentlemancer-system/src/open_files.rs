//! The two production [`OpenFileProbe`]s — the pid's open files, asked of the operating system
//! (ADR-0028).
//!
//! - [`ProcFd`] (Linux): `readlink` of every entry under `<proc_root>/<pid>/fd/`. The root is a
//!   parameter so a test injects a temp tree; production passes `/proc`.
//! - [`Lsof`] (macOS): `lsof -n -P -a -p <pid> -Fn`, a shell-out like `ps` (no new dependency,
//!   no `unsafe`; `-n -P` measured ~3.4 ms against ~52 ms without, on macOS). The
//!   program is a parameter so a test points it at a script replaying a recorded output.
//!
//! Both return the paths exactly as the operating system spelled them; canonicalising them
//! against a root is the consumer's job (`agentlemancer_agents::omp::fd_evidence`), done once, so
//! the two probes cannot disagree about it.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use agentlemancer_core::calendar::days_from_civil;
use agentlemancer_core::domain::Timestamp;
use agentlemancer_core::ports::{
    OpenFileProbe, OpenFilesError, Pid, ProcessFactError, ProcessStart,
};

use crate::run_with_timeout;

/// The `lsof` flags, in order, before `<pid>` and the field selector: no host or port name
/// resolution (`-n -P`), AND the selections (`-a`), select one pid (`-p`).
pub const LSOF_ARGS: [&str; 4] = ["-n", "-P", "-a", "-p"];

/// The `lsof` field selector: names only, one `n<path>` line per open file (plus lsof's own
/// `p<pid>` and `f<fd>` lines).
pub const LSOF_FIELDS: &str = "-Fn";

/// The `lsof` flags, in order, before `<pid>` and the field selector, for a working folder: no host or port name
/// resolution (`-n -P`), AND the selections (`-a`), only the `cwd` descriptor (`-d cwd`), select one pid (`-p`).
pub const LSOF_CWD_ARGS: [&str; 6] = ["-n", "-P", "-a", "-d", "cwd", "-p"];

/// `ps`'s flags, in order, before `<pid>`, for a start: the launch time with no header (`lstart=`), one pid.
pub const PS_LSTART_ARGS: [&str; 3] = ["-o", "lstart=", "-p"];

/// Linux's probe: the links under `<proc_root>/<pid>/fd/`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcFd {
    proc_root: PathBuf,
}

impl ProcFd {
    /// A probe reading `<proc_root>/<pid>/fd/`. Production passes `/proc`; a test passes a
    /// temp tree whose `fd/` entries are symlinks (and, for the unreadable case, a non-link).
    #[must_use]
    pub fn new(proc_root: impl Into<PathBuf>) -> Self {
        Self {
            proc_root: proc_root.into(),
        }
    }
}

impl OpenFileProbe for ProcFd {
    /// Every entry of `<proc_root>/<pid>/fd/` read as a link target. A missing `fd/` directory
    /// (the pid is gone) is `Unreadable`, not an empty table: "this pid holds nothing open" is
    /// a claim only a readable table can make.
    fn open_files(&self, pid: Pid) -> Result<Vec<PathBuf>, OpenFilesError> {
        let fd_dir = self.proc_root.join(pid.as_u32().to_string()).join("fd");
        let entries = match std::fs::read_dir(&fd_dir) {
            Ok(entries) => entries,
            Err(error) => {
                return Err(OpenFilesError::Unreadable {
                    pid,
                    reason: format!("cannot list {}: {error}", fd_dir.display()),
                });
            }
        };
        let mut paths = Vec::new();
        for entry in entries {
            let entry = match entry {
                Ok(entry) => entry,
                Err(error) => {
                    return Err(OpenFilesError::Unreadable {
                        pid,
                        reason: format!("unreadable entry in {}: {error}", fd_dir.display()),
                    });
                }
            };
            let link = match std::fs::read_link(entry.path()) {
                Ok(link) => link,
                Err(error) => {
                    let name = entry.file_name();
                    return Err(OpenFilesError::Unreadable {
                        pid,
                        reason: format!(
                            "cannot readlink {} in {}: {error}",
                            name.to_string_lossy(),
                            fd_dir.display()
                        ),
                    });
                }
            };
            paths.push(link);
        }
        Ok(paths)
    }

    /// `readlink <proc_root>/<pid>/cwd`: computed in memory by the kernel — no subprocess, no wait on the folder's
    /// filesystem. A vanished or denied pid is `Unreadable`; a target that is not UTF-8, is relative or is Linux's
    /// `" (deleted)"` spelling of a removed folder is `Unusable`.
    fn working_folder(&self, pid: Pid) -> Result<PathBuf, ProcessFactError> {
        let path = self.proc_root.join(pid.as_u32().to_string()).join("cwd");
        let link = std::fs::read_link(&path).map_err(|error| ProcessFactError::Unreadable {
            pid,
            reason: format!("cannot readlink {}: {error}", path.display()),
        })?;
        let Some(text) = link.to_str() else {
            return Err(ProcessFactError::Unusable {
                pid,
                found: "not UTF-8".to_owned(),
            });
        };
        if !link.is_absolute() {
            return Err(ProcessFactError::Unusable {
                pid,
                found: "relative".to_owned(),
            });
        }
        if text.ends_with(" (deleted)") {
            return Err(ProcessFactError::Unusable {
                pid,
                found: "its folder was deleted".to_owned(),
            });
        }
        Ok(link)
    }

    /// The start on the wall clock, placed through `/proc/uptime` (`CLOCK_BOOTTIME`, centiseconds) and field 22 of
    /// `/proc/<pid>/stat` — never `/proc/stat`'s whole-second `btime`, which placed every start 645 ms early on
    /// the development machine (ADR-0059). Two procfs reads, no subprocess. The interval is about 20 ms wide.
    fn started(&self, pid: Pid) -> Result<ProcessStart, ProcessFactError> {
        let uptime_path = self.proc_root.join("uptime");
        let before = SystemTime::now();
        let uptime = std::fs::read_to_string(&uptime_path);
        let after = SystemTime::now();
        let uptime = uptime.map_err(|error| ProcessFactError::Unavailable {
            probe: uptime_path.clone(),
            reason: error.to_string(),
        })?;
        let Some(uptime_centis) = parse_uptime_centis(&uptime) else {
            return Err(ProcessFactError::Unusable {
                pid,
                found: "uptime unparseable".to_owned(),
            });
        };
        let stat_path = self.proc_root.join(pid.as_u32().to_string()).join("stat");
        let stat = std::fs::read(&stat_path).map_err(|error| ProcessFactError::Unreadable {
            pid,
            reason: format!("cannot read {}: {error}", stat_path.display()),
        })?;
        let Some(start_ticks) = parse_stat_start_ticks(&String::from_utf8_lossy(&stat)) else {
            return Err(ProcessFactError::Unusable {
                pid,
                found: "stat unparseable".to_owned(),
            });
        };
        if user_hz().is_none() {
            return Err(ProcessFactError::Unavailable {
                probe: stat_path,
                reason: "USER_HZ is not known on this architecture".to_owned(),
            });
        }
        start_window(before, after, uptime_centis, start_ticks).ok_or(ProcessFactError::Unusable {
            pid,
            found: "starts after now".to_owned(),
        })
    }
}

/// macOS's probe: `lsof -n -P -a -p <pid> -Fn`, run under the same bound as `ps`; also `lsof -d cwd` for a working
/// folder and `ps -o lstart=` for a start (ADR-0059).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lsof {
    program: PathBuf,
    ps: PathBuf,
}

impl Lsof {
    /// A probe running `program` with [`LSOF_ARGS`], the pid and [`LSOF_FIELDS`]. Production
    /// passes `lsof` (resolved on `PATH`); a test passes a script replaying recorded output.
    /// The start is asked of `ps` on `PATH` (a unit test points it at a replaying script).
    #[must_use]
    pub fn new(program: impl Into<PathBuf>) -> Self {
        Self {
            program: program.into(),
            ps: PathBuf::from("ps"),
        }
    }

    /// Test-only: the same probe asking `ps` (for `-o lstart=`) of a script replaying recorded
    /// output.
    #[cfg(test)]
    #[must_use]
    pub(crate) fn with_ps(mut self, ps: impl Into<PathBuf>) -> Self {
        self.ps = ps.into();
        self
    }
}

/// Runs `command` (`program`) under the one-second bound and returns its stdout of a zero exit: `Unavailable` when
/// it cannot be spawned or outlives the bound, `Unreadable` on a non-zero exit (a pid the program cannot see).
fn bounded_stdout(
    program: &Path,
    command: &mut Command,
    pid: Pid,
    name: &str,
) -> Result<Vec<u8>, ProcessFactError> {
    let output = match run_with_timeout(command, Duration::from_millis(1_000)) {
        Ok(Some(output)) => output,
        Ok(None) => {
            return Err(ProcessFactError::Unavailable {
                probe: program.to_path_buf(),
                reason: "timed out".to_owned(),
            });
        }
        Err(source) => {
            return Err(ProcessFactError::Unavailable {
                probe: program.to_path_buf(),
                reason: format!("spawn: {source}"),
            });
        }
    };
    if !output.status.success() {
        return Err(ProcessFactError::Unreadable {
            pid,
            reason: format!("{name} exited {status}", status = output.status),
        });
    }
    Ok(output.stdout)
}

impl OpenFileProbe for Lsof {
    /// The `n` lines of the run's output ([`parse_lsof_names`]). A non-zero exit is
    /// `Unreadable` (lsof exits 1 having printed nothing for a pid it cannot see); a program
    /// that cannot be run is `Unavailable`.
    fn open_files(&self, pid: Pid) -> Result<Vec<PathBuf>, OpenFilesError> {
        let pid_str = OsString::from(pid.as_u32().to_string());
        let mut command = Command::new(&self.program);
        command
            .arg(LSOF_ARGS[0])
            .arg(LSOF_ARGS[1])
            .arg(LSOF_ARGS[2])
            .arg(LSOF_ARGS[3])
            .arg(&pid_str)
            .arg(LSOF_FIELDS);
        let outcome =
            run_with_timeout(&mut command, Duration::from_millis(1_000)).map_err(|source| {
                OpenFilesError::Unavailable {
                    probe: self.program.clone(),
                    reason: format!("spawn: {source}"),
                }
            });
        let output = match outcome {
            Ok(Some(output)) => output,
            Ok(None) => {
                return Err(OpenFilesError::Unavailable {
                    probe: self.program.clone(),
                    reason: "timed out".to_owned(),
                });
            }
            Err(error) => return Err(error),
        };
        if !output.status.success() {
            return Err(OpenFilesError::Unreadable {
                pid,
                reason: format!("lsof exited {status}", status = output.status),
            });
        }
        let stdout = String::from_utf8_lossy(&output.stdout);
        Ok(parse_lsof_names(&stdout))
    }

    /// The `fcwd` row of `lsof -n -P -a -d cwd -p <pid> -Fn` ([`parse_lsof_cwd`]). A non-zero exit (lsof exits 1 for
    /// a pid it cannot see — vanished, or denied) is `Unreadable`; a program that cannot run or a run that times out
    /// is `Unavailable`; an answer that is not a folder is `Unusable`.
    fn working_folder(&self, pid: Pid) -> Result<PathBuf, ProcessFactError> {
        let mut command = Command::new(&self.program);
        command
            .args(LSOF_CWD_ARGS)
            .arg(pid.as_u32().to_string())
            .arg(LSOF_FIELDS);
        let stdout = bounded_stdout(&self.program, &mut command, pid, "lsof")?;
        parse_lsof_cwd(&stdout).map_err(|found| ProcessFactError::Unusable { pid, found })
    }

    /// `ps -o lstart= -p <pid>` in UTC and the C locale ([`parse_lstart`]): a whole-second start, so the interval is
    /// `[S, S + 1 s)` and `whole_second` is set — the known one-second limit of macOS (ADR-0059).
    fn started(&self, pid: Pid) -> Result<ProcessStart, ProcessFactError> {
        let mut command = Command::new(&self.ps);
        command
            .args(PS_LSTART_ARGS)
            .arg(pid.as_u32().to_string())
            .env("TZ", "UTC0")
            .env("LC_ALL", "C");
        let stdout = bounded_stdout(&self.ps, &mut command, pid, "ps")?;
        let text = String::from_utf8_lossy(&stdout);
        if text.trim().is_empty() {
            return Err(ProcessFactError::Unreadable {
                pid,
                reason: "ps printed no start".to_owned(),
            });
        }
        let Some(second) = parse_lstart(&text) else {
            return Err(ProcessFactError::Unusable {
                pid,
                found: "an unparseable start".to_owned(),
            });
        };
        Ok(ProcessStart {
            earliest: Timestamp::new(second.as_millis().saturating_sub(1)),
            latest: Timestamp::new(second.as_millis().saturating_add(1_000)),
            whole_second: true,
        })
    }
}

/// The paths in `lsof -F` output: every line starting `n`, minus that prefix, in order. `p`,
/// `f` and any other field lines are skipped.
#[must_use]
pub fn parse_lsof_names(stdout: &str) -> Vec<PathBuf> {
    stdout
        .lines()
        .filter(|line| line.starts_with('n'))
        .map(|line| PathBuf::from(std::ffi::OsString::from(line[1..].to_owned())))
        .collect()
}

/// The probe for the operating system this binary was built for: [`ProcFd`] at `/proc` on
/// Linux, [`Lsof`] on `PATH` everywhere else.
#[must_use]
pub fn platform_open_file_probe() -> Box<dyn OpenFileProbe> {
    if cfg!(target_os = "linux") {
        Box::new(ProcFd::new("/proc".to_owned()))
    } else {
        Box::new(Lsof::new("lsof".to_owned()))
    }
}

/// `lsof`'s labelled `fcwd` row of one pid, as a working folder: the `n` line that follows the single `fcwd` line.
/// `Err` names why the answer is unusable (ADR-0059): the bytes are not UTF-8, there is no or more than one `fcwd`
/// row, or the name is not absolute, holds `\` (lsof's escaping of unprintable bytes, whose real spelling is not
/// recoverable) or a control character, or ends in `)` after a ` (` (lsof's own annotation of a name it could not
/// resolve). An over-refusal costs only an unresolved folder at the consumer, the safe side.
///
/// # Errors
///
/// The reason, in words, for any of the above.
pub fn parse_lsof_cwd(stdout: &[u8]) -> Result<PathBuf, String> {
    let text = std::str::from_utf8(stdout).map_err(|_| "not UTF-8".to_owned())?;
    let mut rows = 0_usize;
    let mut name: Option<&str> = None;
    let mut after_cwd = false;
    for line in text.lines() {
        if line == "fcwd" {
            rows += 1;
            after_cwd = true;
        } else if line.starts_with('f') {
            after_cwd = false;
        } else if let Some(rest) = line.strip_prefix('n')
            && after_cwd
        {
            name = Some(rest);
            after_cwd = false;
        }
    }
    if rows > 1 {
        return Err("two cwd rows".to_owned());
    }
    let Some(name) = name else {
        return Err("no cwd row".to_owned());
    };
    if !name.starts_with('/') {
        return Err("the cwd name is not absolute".to_owned());
    }
    if name.contains('\\') {
        return Err("the cwd name is escaped".to_owned());
    }
    if name.chars().any(char::is_control) {
        return Err("the cwd name holds a control character".to_owned());
    }
    if name.ends_with(')') && name.contains(" (") {
        return Err("the cwd name is annotated".to_owned());
    }
    Ok(PathBuf::from(name))
}

/// The C-locale month abbreviations of `ps -o lstart=`, January first.
const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// The C-locale weekday abbreviations (`%a`); required, never used.
const WEEKDAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];

/// Days in `month` (1–12) of `year`.
const fn days_in_month(year: i64, month: i64) -> i64 {
    match month {
        2 if (year % 4 == 0 && year % 100 != 0) || year % 400 == 0 => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// `ps -o lstart=` under `LC_ALL=C` and `TZ=UTC0` (`Mon Nov 16 12:00:00 2026`, the day space-padded) as the UTC
/// wall-clock millisecond of its whole second. `None` for anything else: a weekday or month that is not a C
/// abbreviation, a day, time or year out of range, a word too many or too few.
#[must_use]
pub fn parse_lstart(stdout: &str) -> Option<Timestamp> {
    let mut words = stdout.split_whitespace();
    let weekday = words.next()?;
    let month = words.next()?;
    let day = words.next()?;
    let time = words.next()?;
    let year = words.next()?;
    if words.next().is_some() || !WEEKDAYS.contains(&weekday) {
        return None;
    }
    let month = i64::try_from(MONTHS.iter().position(|name| *name == month)?).ok()? + 1;
    let year: i64 = year
        .parse()
        .ok()
        .filter(|year| (1970..=9999).contains(year))?;
    let day: i64 = day
        .parse()
        .ok()
        .filter(|day| (1..=days_in_month(year, month)).contains(day))?;
    let mut clock = time.split(':');
    let hour: i64 = clock
        .next()?
        .parse()
        .ok()
        .filter(|hour| (0..24).contains(hour))?;
    let minute: i64 = clock
        .next()?
        .parse()
        .ok()
        .filter(|minute| (0..60).contains(minute))?;
    let second: i64 = clock
        .next()?
        .parse()
        .ok()
        .filter(|second| (0..61).contains(second))?;
    if clock.next().is_some() {
        return None;
    }
    let seconds = days_from_civil(year, month, day) * 86_400 + hour * 3_600 + minute * 60 + second;
    Some(Timestamp::new(seconds * 1_000))
}

/// The wall-clock interval holding a start `start_ticks` (`USER_HZ` = 100, i.e. centiseconds) after boot, given an
/// uptime of `uptime_centis` read between the realtime readings `before` and `after`. `None` when the start is after
/// the uptime (a process cannot start after now). Rounded outward to whole milliseconds, so it only ever widens;
/// its width is `20 ms + (after − before)` (ADR-0059).
fn start_window(
    before: SystemTime,
    after: SystemTime,
    uptime_centis: u64,
    start_ticks: u64,
) -> Option<ProcessStart> {
    let age_ms = i64::try_from(uptime_centis.checked_sub(start_ticks)?.checked_mul(10)?).ok()?;
    let floor_ms = before.duration_since(UNIX_EPOCH).ok()?.as_millis();
    let ceil_ms = after
        .duration_since(UNIX_EPOCH)
        .ok()?
        .as_nanos()
        .div_ceil(1_000_000);
    let earliest = i64::try_from(floor_ms)
        .ok()?
        .checked_sub(age_ms)?
        .checked_sub(10)?;
    let latest = i64::try_from(ceil_ms)
        .ok()?
        .checked_sub(age_ms)?
        .checked_add(10)?;
    Some(ProcessStart {
        earliest: Timestamp::new(earliest),
        latest: Timestamp::new(latest),
        whole_second: false,
    })
}

/// `/proc/uptime`'s first field, `<secs>.<2 digits>`, as whole hundredths of a second (exact integer parse).
fn parse_uptime_centis(text: &str) -> Option<u64> {
    let field = text.split_whitespace().next()?;
    let (whole, fraction) = field.split_once('.')?;
    if fraction.len() != 2 || !fraction.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    if whole.is_empty() || !whole.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    whole
        .parse::<u64>()
        .ok()?
        .checked_mul(100)?
        .checked_add(fraction.parse().ok()?)
}

/// Field 22 of `/proc/<pid>/stat` (`starttime`, in `USER_HZ` ticks since boot). Field 2 is `(comm)` and may hold
/// spaces and parentheses, so the fields are counted from after the **last** `)`: that text starts at field 3.
fn parse_stat_start_ticks(stat: &str) -> Option<u64> {
    let (_, after_comm) = stat.rsplit_once(')')?;
    after_comm.split_whitespace().nth(19)?.parse().ok()
}

/// The kernel's fixed `USER_HZ` where it is known (`x86_64` and `aarch64`: 100), else `None` — never a guess.
const fn user_hz() -> Option<u64> {
    if cfg!(any(target_arch = "x86_64", target_arch = "aarch64")) {
        Some(100)
    } else {
        None
    }
}

#[cfg(test)]
mod process_fact_tests {
    #![expect(
        clippy::expect_used,
        reason = "a test's failed `expect` is its failure, named by its message"
    )]

    use std::os::unix::fs::symlink;
    use std::time::Duration;

    use super::*;

    fn ms(millis: u64) -> SystemTime {
        UNIX_EPOCH + Duration::from_millis(millis)
    }

    fn fake_proc(pid: u32, stat: Option<&str>, uptime: Option<&str>) -> tempfile::TempDir {
        let root = tempfile::tempdir().expect("temp dir");
        std::fs::create_dir(root.path().join(pid.to_string())).expect("pid dir");
        if let Some(stat) = stat {
            std::fs::write(root.path().join(pid.to_string()).join("stat"), stat).expect("stat");
        }
        if let Some(uptime) = uptime {
            std::fs::write(root.path().join("uptime"), uptime).expect("uptime");
        }
        root
    }

    fn stat_line(comm: &str, start_ticks: u64) -> String {
        // pid (comm) then field 3 (the state, `S`) and fields 4..=21 (18 fillers); field 22 = start_ticks.
        let filler = vec!["0"; 18].join(" ");
        format!("4242 ({comm}) S {filler} {start_ticks} 0 0\n")
    }

    #[test]
    fn start_window_has_exact_bounds_and_only_widens() {
        // uptime 100.00 s, start at 98.50 s: age 1 500 ms; read between 1 000.4 ms and 1 000.9 ms.
        let window = start_window(
            UNIX_EPOCH + Duration::from_micros(1_000_400),
            UNIX_EPOCH + Duration::from_micros(1_000_900),
            10_000,
            9_850,
        )
        .expect("a start before now");
        assert_eq!(window.earliest, Timestamp::new(1_000 - 1_500 - 10));
        assert_eq!(window.latest, Timestamp::new(1_001 - 1_500 + 10));
        assert!(!window.whole_second);
    }

    #[test]
    fn start_window_refuses_a_start_after_the_uptime() {
        assert!(start_window(ms(5_000), ms(5_000), 100, 101).is_none());
        assert!(start_window(ms(5_000), ms(5_000), 100, 100).is_some());
    }

    #[test]
    fn start_window_is_narrow_against_the_capture_margins() {
        let window = start_window(ms(1_000_000), ms(1_000_000), 50_000, 40_000).expect("window");
        let width = window.latest.as_millis() - window.earliest.as_millis();
        assert!(
            width <= 21,
            "width {width} ms must stay far under D2's 317 ms margin"
        );
    }

    #[test]
    fn stat_and_uptime_parsers_are_exact() {
        assert_eq!(
            parse_stat_start_ticks(&stat_line("a ) (b c", 777)),
            Some(777)
        );
        assert_eq!(parse_stat_start_ticks("1 (x) S 0 0\n"), None);
        assert_eq!(
            parse_stat_start_ticks("1 (x) S 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 abc\n"),
            None
        );
        assert_eq!(parse_uptime_centis("12345.67 999.00\n"), Some(1_234_567));
        assert_eq!(parse_uptime_centis("12345.6 1\n"), None);
        assert_eq!(parse_uptime_centis("12345 1\n"), None);
        assert_eq!(parse_uptime_centis("-1.00 1\n"), None);
        assert_eq!(parse_uptime_centis(""), None);
    }

    #[test]
    fn procfd_reads_the_start_from_a_fake_procfs_whose_comm_holds_parentheses() {
        let root = fake_proc(
            4242,
            Some(&stat_line("a ) (b c", 90_000)),
            Some("1000.00 5.00\n"),
        );
        let probe = ProcFd::new(root.path());
        let start = probe.started(Pid::new(4242)).expect("a readable start");
        assert!(!start.whole_second);
        assert!(start.earliest < start.latest);
        // age = 100 s: the start is about 100 s before now.
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock")
            .as_millis();
        let now = i64::try_from(now).expect("fits");
        assert!((now - 100_000 - start.latest.as_millis()).abs() < 5_000);
    }

    #[test]
    fn procfd_start_is_unusable_or_unreadable_without_a_guess() {
        let malformed = fake_proc(7, Some(&stat_line("x", 1)), Some("garbage\n"));
        assert!(matches!(
            ProcFd::new(malformed.path()).started(Pid::new(7)),
            Err(ProcessFactError::Unusable { .. })
        ));
        let no_uptime = fake_proc(7, Some(&stat_line("x", 1)), None);
        assert!(matches!(
            ProcFd::new(no_uptime.path()).started(Pid::new(7)),
            Err(ProcessFactError::Unavailable { .. })
        ));
        let after_now = fake_proc(7, Some(&stat_line("x", 500)), Some("1.00 1.00\n"));
        assert!(matches!(
            ProcFd::new(after_now.path()).started(Pid::new(7)),
            Err(ProcessFactError::Unusable { .. })
        ));
        let no_stat = fake_proc(7, None, Some("1.00 1.00\n"));
        assert!(matches!(
            ProcFd::new(no_stat.path()).started(Pid::new(7)),
            Err(ProcessFactError::Unreadable { .. })
        ));
        let no_pid = fake_proc(8, None, Some("1.00 1.00\n"));
        assert!(matches!(
            ProcFd::new(no_pid.path()).started(Pid::new(7)),
            Err(ProcessFactError::Unreadable { .. })
        ));
    }

    #[test]
    fn procfd_working_folder_refuses_what_is_not_an_absolute_utf8_live_folder() {
        use std::ffi::OsStr;
        use std::os::unix::ffi::OsStrExt;
        let root = fake_proc(9, None, None);
        let cwd = root.path().join("9").join("cwd");
        let probe = ProcFd::new(root.path());
        let pid = Pid::new(9);

        symlink("/work/tree", &cwd).expect("link");
        assert_eq!(probe.working_folder(pid), Ok(PathBuf::from("/work/tree")));
        std::fs::remove_file(&cwd).expect("rm");

        for (target, what) in [
            (OsStr::new("relative/dir"), "relative"),
            (OsStr::new("/x (deleted)"), "deleted"),
            (OsStr::from_bytes(b"/bad\xff"), "not UTF-8"),
        ] {
            symlink(target, &cwd).expect("link");
            assert!(
                matches!(
                    probe.working_folder(pid),
                    Err(ProcessFactError::Unusable { .. })
                ),
                "{what}"
            );
            std::fs::remove_file(&cwd).expect("rm");
        }

        // Not a link (the kernel's refusal shape for a denied or vanished entry): Unreadable.
        std::fs::write(&cwd, "").expect("file");
        assert!(matches!(
            probe.working_folder(pid),
            Err(ProcessFactError::Unreadable { .. })
        ));
        assert!(matches!(
            probe.working_folder(Pid::new(10)),
            Err(ProcessFactError::Unreadable { .. })
        ));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn procfd_reads_a_real_childs_working_folder_and_start() {
        use std::process::Stdio;
        if crate::isolated_test::isolated(
            module_path!(),
            "procfd_reads_a_real_childs_working_folder_and_start",
        )
        .is_none()
        {
            return;
        }
        let folder = tempfile::tempdir().expect("temp dir");
        let older = folder.path().join("older");
        std::fs::write(&older, "x").expect("older");
        let older_mtime = mtime_of(&older);
        let before = SystemTime::now();
        let mut child = std::process::Command::new("cat")
            .current_dir(folder.path())
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()
            .expect("spawn cat");
        let after = SystemTime::now();
        let pid = Pid::new(child.id());
        let probe = ProcFd::new("/proc");

        let working = probe.working_folder(pid).expect("a live child's cwd");
        assert_eq!(working, folder.path().canonicalize().expect("canonical"));
        let probe_before = SystemTime::now();
        let start = probe.started(pid).expect("a live child's start");
        let probe_after = SystemTime::now();
        let millis = |time: SystemTime| {
            i64::try_from(time.duration_since(UNIX_EPOCH).expect("clock").as_millis())
                .expect("fits")
        };
        let ceil_millis = |time: SystemTime| {
            i64::try_from(
                time.duration_since(UNIX_EPOCH)
                    .expect("clock")
                    .as_nanos()
                    .div_ceil(1_000_000),
            )
            .expect("fits")
        };
        assert!(start.earliest.as_millis() < millis(after), "{start:?}");
        assert!(start.latest.as_millis() > millis(before), "{start:?}");
        // The width is the 20 ms of two centisecond fields plus the time the uptime read took,
        // and that read happened inside this measured call (ADR-0059): never whole seconds.
        let read_took = ceil_millis(probe_after) - millis(probe_before);
        assert!(
            start.latest.as_millis() - start.earliest.as_millis() <= 20 + read_took,
            "{start:?} is wider than 20 ms plus the {read_took} ms the probe took"
        );
        assert!(
            older_mtime <= start.latest.as_millis(),
            "a file written before the spawn is never after the start"
        );

        // A file written once the clock has cleared the interval is after it (a wait on state, not a sleep).
        while millis(SystemTime::now()) <= start.latest.as_millis() + 10 {
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        let newer = folder.path().join("newer");
        std::fs::write(&newer, "y").expect("newer");
        assert!(mtime_of(&newer) > start.latest.as_millis());

        child.kill().expect("kill");
        child.wait().expect("reap");
        assert!(matches!(
            probe.working_folder(pid),
            Err(ProcessFactError::Unreadable { .. })
        ));
        assert!(matches!(
            probe.started(pid),
            Err(ProcessFactError::Unreadable { .. })
        ));
    }

    #[cfg(target_os = "linux")]
    fn mtime_of(path: &Path) -> i64 {
        let modified = std::fs::metadata(path)
            .expect("meta")
            .modified()
            .expect("mtime");
        i64::try_from(
            modified
                .duration_since(UNIX_EPOCH)
                .expect("clock")
                .as_millis(),
        )
        .expect("fits")
    }

    #[test]
    fn parse_lsof_cwd_reads_the_cwd_row_and_refuses_what_is_not_a_folder() {
        let ok = b"p123\nfcwd\nn/Users/dev/repo\nftxt\nn/usr/bin/claude\n";
        assert_eq!(parse_lsof_cwd(ok), Ok(PathBuf::from("/Users/dev/repo")));
        assert_eq!(
            parse_lsof_cwd(b"p1\nf3\nn/tmp/x\n"),
            Err("no cwd row".to_owned())
        );
        assert_eq!(parse_lsof_cwd(b""), Err("no cwd row".to_owned()));
        assert_eq!(parse_lsof_cwd(b"p1\nfcwd\n"), Err("no cwd row".to_owned()));
        assert_eq!(
            parse_lsof_cwd(b"p1\nfcwd\nn/a\nfcwd\nn/b\n"),
            Err("two cwd rows".to_owned())
        );
        assert_eq!(
            parse_lsof_cwd(b"p1\nfcwd\nn/a\xff\n"),
            Err("not UTF-8".to_owned())
        );
        assert!(parse_lsof_cwd(b"p1\nfcwd\nnrelative\n").is_err());
        assert!(parse_lsof_cwd(b"p1\nfcwd\nn/Users/dev/a\\x20b\n").is_err());
        assert!(parse_lsof_cwd(b"p1\nfcwd\nn/Users/dev/a\tb\n").is_err());
        assert!(parse_lsof_cwd(b"p1\nfcwd\nn/Users/dev/secret (Permission denied)\n").is_err());
    }

    #[test]
    fn parse_lstart_reads_the_c_locale_form_to_the_second() {
        let at = |text: &str| parse_lstart(text).map(Timestamp::as_millis);
        assert_eq!(at("Mon Nov 16 12:00:00 2026\n"), Some(1_794_830_400_000));
        assert_eq!(at("Thu Jan  1 00:00:00 1970"), Some(0));
        assert_eq!(at("Fri Mar  6 01:02:03 2026"), Some(1_772_758_923_000));
        assert_eq!(at("Thu Feb 29 23:59:59 2024"), Some(1_709_251_199_000));
        assert_eq!(at("Wed Feb 29 00:00:00 2023"), None);
        // Century rule: 2000 was a leap year, 2100 is not, so 2100-02-29 names no instant.
        assert_eq!(at("Tue Feb 29 00:00:00 2000"), Some(951_782_400_000));
        assert_eq!(at("Mon Feb 29 12:00:00 2100"), None);
        assert_eq!(at("Mon Nov 16 12:00 2026"), None);
        assert_eq!(at("Mon Nov 16 25:00:00 2026"), None);
        assert_eq!(at("Xyz Nov 16 12:00:00 2026"), None);
        assert_eq!(at("Mon Nov 16 12:00:00 2026 extra"), None);
        assert_eq!(at("garbage"), None);
        assert_eq!(at(""), None);
    }

    /// A stand-in program at `dir/name` running `body`, written by `agentlemancer_testkit`'s
    /// one writer (never a descriptor of this test binary: `ETXTBSY`).
    #[cfg(unix)]
    fn script(dir: &Path, name: &str, body: &str) -> PathBuf {
        let path = dir.join(name);
        agentlemancer_testkit::write_executable(&path, &format!("#!/bin/sh\n{body}\n"))
            .unwrap_or_else(|error| panic!("{error}"));
        path
    }

    #[cfg(unix)]
    #[test]
    fn lsof_replays_a_working_folder_and_treats_a_vanished_or_denied_pid_as_absent() {
        if crate::isolated_test::isolated(
            module_path!(),
            "lsof_replays_a_working_folder_and_treats_a_vanished_or_denied_pid_as_absent",
        )
        .is_none()
        {
            return;
        }
        let dir = tempfile::tempdir().expect("temp dir");
        let pid = Pid::new(55);
        let good = script(
            dir.path(),
            "good",
            "printf 'p55\\nfcwd\\nn/Users/dev/repo\\n'",
        );
        assert_eq!(
            Lsof::new(good).working_folder(pid),
            Ok(PathBuf::from("/Users/dev/repo"))
        );
        let vanished = script(dir.path(), "vanished", "exit 1");
        assert!(matches!(
            Lsof::new(vanished).working_folder(pid),
            Err(ProcessFactError::Unreadable { .. })
        ));
        let annotated = script(
            dir.path(),
            "annotated",
            "printf 'p55\\nfcwd\\nn/x (Permission denied)\\n'",
        );
        assert!(matches!(
            Lsof::new(annotated).working_folder(pid),
            Err(ProcessFactError::Unusable { .. })
        ));
        assert!(matches!(
            Lsof::new(dir.path().join("absent")).working_folder(pid),
            Err(ProcessFactError::Unavailable { .. })
        ));
    }

    #[cfg(unix)]
    #[test]
    fn ps_replays_a_start_with_whole_second_resolution_and_asks_in_utc_and_c() {
        if crate::isolated_test::isolated(
            module_path!(),
            "ps_replays_a_start_with_whole_second_resolution_and_asks_in_utc_and_c",
        )
        .is_none()
        {
            return;
        }
        let dir = tempfile::tempdir().expect("temp dir");
        let pid = Pid::new(55);
        // The stand-in answers only when asked for UTC and the C locale, as the adapter must ask.
        let ps = script(
            dir.path(),
            "ps",
            "[ \"$TZ\" = UTC0 ] && [ \"$LC_ALL\" = C ] && [ \"$*\" = \"-o lstart= -p 55\" ] \
             && printf 'Mon Nov 16 12:00:00 2026\\n'",
        );
        let start = Lsof::new("lsof")
            .with_ps(ps)
            .started(pid)
            .expect("a parsed start");
        assert!(start.whole_second);
        assert_eq!(start.earliest, Timestamp::new(1_794_830_400_000 - 1));
        assert_eq!(start.latest, Timestamp::new(1_794_830_400_000 + 1_000));

        let empty = script(dir.path(), "empty", "exit 1");
        assert!(matches!(
            Lsof::new("lsof").with_ps(empty).started(pid),
            Err(ProcessFactError::Unreadable { .. })
        ));
        let blank = script(dir.path(), "blank", "printf '\\n'");
        assert!(matches!(
            Lsof::new("lsof").with_ps(blank).started(pid),
            Err(ProcessFactError::Unreadable { .. })
        ));
        let garbage = script(dir.path(), "garbage", "printf 'not a date\\n'");
        assert!(matches!(
            Lsof::new("lsof").with_ps(garbage).started(pid),
            Err(ProcessFactError::Unusable { .. })
        ));
    }
}
