//! Windows action runner. Attach the job at creation, before any user code can
//! run or outlive a crash. A failed setup never falls back to an uncontained run.
use std::{
    ffi::OsStr,
    io::{self, PipeReader, Read},
    mem::{size_of, size_of_val},
    os::windows::{
        ffi::{OsStrExt, OsStringExt},
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    path::{Component, Path, PathBuf, Prefix},
    ptr::{null, null_mut},
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

use anyhow::{ensure, Context, Result};
use windows_sys::Win32::{
    Foundation::{
        SetHandleInformation, ERROR_BROKEN_PIPE, HANDLE, HANDLE_FLAG_INHERIT, WAIT_OBJECT_0,
    },
    System::{JobObjects::*, Pipes::PeekNamedPipe, Threading::*},
};

pub(super) struct Outcome {
    pub status: &'static str,
    pub detail: String,
}

fn check(ok: i32) -> io::Result<()> {
    if ok == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

fn wide(value: &OsStr) -> Result<Vec<u16>> {
    let mut units: Vec<_> = value.encode_wide().collect();
    ensure!(!units.contains(&0), "NUL in action path or arguments");
    units.push(0);
    Ok(units)
}

// The Windows loader can hang on a verbatim lpCurrentDirectory, even though
// CreateProcessW succeeds. Use a normal DOS/UNC path only if it identifies
// the exact same directory (trailing dots and spaces can change the target).
fn working_folder(cwd: &Path) -> Result<Vec<u16>> {
    ensure!(cwd.is_absolute(), "Select an absolute working folder");
    let units = wide(cwd.as_os_str())?;
    let Some(Component::Prefix(prefix)) = cwd.components().next() else {
        anyhow::bail!("Unsupported working folder");
    };
    let ordinary = match prefix.kind() {
        Prefix::VerbatimDisk(_) => units[4..].to_vec(),
        Prefix::VerbatimUNC(_, _) => [&units[..2], &units[8..]].concat(),
        Prefix::Disk(_) | Prefix::UNC(_, _) => return Ok(units),
        _ => anyhow::bail!("Unsupported working folder"),
    };
    let path = PathBuf::from(std::ffi::OsString::from_wide(
        &ordinary[..ordinary.len() - 1],
    ));
    ensure!(
        path.canonicalize()? == cwd,
        "Working folder changed before launch"
    );
    Ok(ordinary)
}

// Windows passes one string to a process. Quote for the standard Windows argv
// parser, including runs of backslashes before a quote or the closing quote.
fn command_line(exe: &Path, args: &[String]) -> Result<Vec<u16>> {
    let mut line = std::ffi::OsString::from("\"");
    line.push(exe);
    line.push("\"");
    for arg in args {
        let mut encoded = String::from(" \"");
        let mut slashes = 0;
        for c in arg.chars() {
            if c == '\\' {
                slashes += 1;
                continue;
            }
            let count = if c == '"' { slashes * 2 + 1 } else { slashes };
            encoded.extend(std::iter::repeat_n('\\', count));
            encoded.push(c);
            slashes = 0;
        }
        encoded.extend(std::iter::repeat_n('\\', slashes * 2));
        encoded.push('"');
        line.push(encoded);
    }
    let line = wide(&line)?;
    ensure!(
        line.len() <= 32_767,
        "Action exceeds Windows command line limit"
    );
    Ok(line)
}

struct Attributes(Vec<usize>);

impl Drop for Attributes {
    fn drop(&mut self) {
        // SAFETY: Constructed only after successful initialization.
        unsafe { DeleteProcThreadAttributeList(self.0.as_mut_ptr().cast()) }
    }
}

fn launch(
    exe: &Path,
    args: &[String],
    cwd: &Path,
    cancel: &AtomicBool,
) -> Result<Option<(OwnedHandle, OwnedHandle, PipeReader, PipeReader)>> {
    ensure!(
        exe.is_absolute()
            && exe
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("exe")),
        "Select an absolute .exe path"
    );
    let app = wide(exe.as_os_str())?;
    let cwd = working_folder(cwd)?;
    let mut line = command_line(exe, args)?;
    let (stdin, eof) = io::pipe()?;
    drop(eof);
    let (stdout, out) = io::pipe()?;
    let (stderr, err) = io::pipe()?;
    let streams = [
        stdin.as_raw_handle(),
        out.as_raw_handle(),
        err.as_raw_handle(),
    ];

    // SAFETY: All handles have unique RAII owners. Both attribute arrays,
    // strings and aligned list storage live through CreateProcessW. Only the
    // three child pipe ends are inherited, never the job's kill-on-close handle.
    unsafe {
        let raw = CreateJobObjectW(null(), null());
        if raw.is_null() {
            return Err(io::Error::last_os_error().into());
        }
        let job = OwnedHandle::from_raw_handle(raw);
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        check(SetInformationJobObject(
            raw,
            JobObjectExtendedLimitInformation,
            (&raw const limits).cast(),
            size_of_val(&limits) as u32,
        ))?;
        let jobs = [raw];
        let mut bytes = 0;
        InitializeProcThreadAttributeList(null_mut(), 2, 0, &mut bytes);
        ensure!(bytes > 0, "Could not allocate Windows process attributes");
        let mut buf = vec![0usize; bytes.div_ceil(size_of::<usize>())];
        let list = buf.as_mut_ptr().cast();
        check(InitializeProcThreadAttributeList(list, 2, 0, &mut bytes))?;
        let _attributes = Attributes(buf);
        for handle in streams {
            check(SetHandleInformation(
                handle,
                HANDLE_FLAG_INHERIT,
                HANDLE_FLAG_INHERIT,
            ))?;
        }
        for (key, handles) in [
            (PROC_THREAD_ATTRIBUTE_JOB_LIST, jobs.as_slice()),
            (PROC_THREAD_ATTRIBUTE_HANDLE_LIST, streams.as_slice()),
        ] {
            check(UpdateProcThreadAttribute(
                list,
                0,
                key as usize,
                handles.as_ptr().cast(),
                size_of_val(handles),
                null_mut(),
                null(),
            ))?;
        }
        let startup = STARTUPINFOEXW {
            StartupInfo: STARTUPINFOW {
                cb: size_of::<STARTUPINFOEXW>() as u32,
                dwFlags: STARTF_USESTDHANDLES,
                hStdInput: streams[0],
                hStdOutput: streams[1],
                hStdError: streams[2],
                ..Default::default()
            },
            lpAttributeList: list,
        };
        let mut info = PROCESS_INFORMATION::default();
        if cancel.load(Ordering::Acquire) {
            return Ok(None);
        }
        check(CreateProcessW(
            app.as_ptr(),
            line.as_mut_ptr(),
            null(),
            null(),
            1,
            CREATE_NO_WINDOW | EXTENDED_STARTUPINFO_PRESENT,
            null(),
            cwd.as_ptr(),
            &startup.StartupInfo,
            &mut info,
        ))
        .context("Could not start action in a Windows job")?;
        drop(OwnedHandle::from_raw_handle(info.hThread));
        Ok(Some((
            job,
            OwnedHandle::from_raw_handle(info.hProcess),
            stdout,
            stderr,
        )))
    }
}

const TAIL_LIMIT: usize = 30 * 1024;

#[derive(Default)]
struct Tail {
    data: Vec<u8>,
    truncated: bool,
}

impl Tail {
    // One bounded pass per stream keeps cancellation responsive even when
    // both streams are full. Each pipe has exactly one reader.
    fn pump(&mut self, pipe: &mut PipeReader) -> io::Result<bool> {
        let mut ready = 0;
        // SAFETY: pipe owns a live read handle and ready is writable.
        let peek = unsafe {
            PeekNamedPipe(
                pipe.as_raw_handle(),
                null_mut(),
                0,
                null_mut(),
                &mut ready,
                null_mut(),
            )
        };
        if peek == 0 {
            let error = io::Error::last_os_error();
            if error.raw_os_error() == Some(ERROR_BROKEN_PIPE as i32) {
                return Ok(false);
            }
            return Err(error);
        }
        if ready == 0 {
            return Ok(false);
        }
        let mut buf = [0; 8192];
        let size = buf.len().min(ready as usize);
        let n = pipe.read(&mut buf[..size])?;
        if self.data.len() + n > TAIL_LIMIT {
            self.data.drain(..self.data.len() + n - TAIL_LIMIT);
            self.truncated = true;
        }
        self.data.extend_from_slice(&buf[..n]);
        Ok(n != 0)
    }

    fn render(&self) -> String {
        let text = String::from_utf8_lossy(&self.data);
        let start = text.len().saturating_sub(TAIL_LIMIT);
        let marker = if self.truncated || start > 0 {
            "[truncated]\n"
        } else {
            ""
        };
        format!("{marker}{}", &text[text.ceil_char_boundary(start)..])
    }
}

fn active(job: HANDLE) -> io::Result<bool> {
    let mut counts = JOBOBJECT_BASIC_ACCOUNTING_INFORMATION::default();
    // SAFETY: The job remains open and counts matches the requested class.
    unsafe {
        check(QueryInformationJobObject(
            job,
            JobObjectBasicAccountingInformation,
            (&raw mut counts).cast(),
            size_of_val(&counts) as u32,
            null_mut(),
        ))?;
    }
    Ok(counts.ActiveProcesses > 0)
}

// Only the reviewed command is code. The current folder is passed separately
// to CreateProcessW. Names, URLs and project paths never enter the script.
pub(super) fn script(
    command: &str,
    cwd: &Path,
    timeout: Duration,
    cancel: &AtomicBool,
) -> Result<Outcome> {
    use base64::{engine::general_purpose::STANDARD, Engine};
    let shell = PathBuf::from(std::env::var_os("SystemRoot").context("Missing SystemRoot")?)
        .join("System32/WindowsPowerShell/v1.0/powershell.exe");
    ensure!(!command.contains('\0'), "NUL in command");
    let body = format!(
        "[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)\n\
         $env:T3CODE_PROJECT_ROOT = $PWD.ProviderPath\n\
         $env:T3CODE_WORKTREE_PATH = $null\n{command}"
    );
    let bytes: Vec<u8> = body.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let args = [
        "-NoLogo".into(),
        "-NoProfile".into(),
        "-NonInteractive".into(),
        "-OutputFormat".into(),
        "Text".into(),
        "-EncodedCommand".into(),
        STANDARD.encode(bytes),
    ];
    execute(&shell, &args, cwd, timeout, cancel)
}

fn execute(
    exe: &Path,
    args: &[String],
    cwd: &Path,
    timeout: Duration,
    cancel: &AtomicBool,
) -> Result<Outcome> {
    if timeout.is_zero() {
        return Ok(Outcome {
            status: "timeout",
            detail: "No time left to start action".into(),
        });
    }
    let Some((job, process, mut stdout, mut stderr)) = launch(exe, args, cwd, cancel)? else {
        return Ok(Outcome {
            status: "stopped",
            detail: "Cancelled before launch".into(),
        });
    };
    let started = Instant::now();
    let mut out = Tail::default();
    let mut err = Tail::default();
    // Once launched, no error can imply the operation was safe to repeat.
    let mut monitor = || -> Result<(&'static str, u32)> {
        let mut stop = None;
        while active(job.as_raw_handle())? {
            if let Some((_, at)) = stop {
                ensure!(
                    Instant::now().duration_since(at) < Duration::from_secs(2),
                    "Could not confirm process tree termination"
                );
            } else if cancel.load(Ordering::Acquire) || started.elapsed() >= timeout {
                let reason = if cancel.load(Ordering::Acquire) {
                    "stopped"
                } else {
                    "timeout"
                };
                // SAFETY: This private job contains only the action and descendants.
                check(unsafe { TerminateJobObject(job.as_raw_handle(), 1) })?;
                stop = Some((reason, Instant::now()));
            }
            if !(out.pump(&mut stdout)? | err.pump(&mut stderr)?) {
                std::thread::sleep(Duration::from_millis(15));
            }
        }
        let drain = Instant::now();
        while out.pump(&mut stdout)? | err.pump(&mut stderr)? {
            ensure!(
                drain.elapsed() < Duration::from_secs(2),
                "Output stream remained active after exit"
            );
        }
        let mut code = 0;
        // SAFETY: The process handle remains live and code is writable.
        unsafe {
            ensure!(
                WaitForSingleObject(process.as_raw_handle(), 2000) == WAIT_OBJECT_0,
                "Could not confirm action exit"
            );
            check(GetExitCodeProcess(process.as_raw_handle(), &mut code))?;
        }
        let status = stop
            .map(|s| s.0)
            .unwrap_or(if code == 0 { "completed" } else { "failed" });
        Ok((status, code))
    };
    let (status, summary) = match monitor() {
        Ok((status, code)) => (status, format!("Exit code {code}")),
        Err(error) => ("needs review", format!("Exit unconfirmed. {error:#}")),
    };
    Ok(Outcome {
        status,
        detail: format!(
            "{summary}\nstdout\n{}\nstderr\n{}",
            out.render(),
            err.render()
        ),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{env, io::Write, os::windows::process::CommandExt, process::Command, thread};

    const QUOTED: &str = "α & | \"a\\\\\"b\" C:\\space here\\";

    // Run only this fixture in a copy of the test executable. The second
    // filter is inert for libtest and carries the fixture's input verbatim.
    fn args(input: &str) -> Vec<String> {
        let module = module_path!().split_once("::").unwrap().1;
        vec![
            "--exact".into(),
            format!("{module}::child_fixture"),
            "--nocapture".into(),
            "--skip".into(),
            input.into(),
        ]
    }

    #[test]
    fn child_fixture() {
        let input = env::args().next_back().unwrap();
        if !env::args().skip(1).eq(args(&input)) {
            return;
        }
        match input.as_str() {
            QUOTED => {
                assert_eq!(io::stdin().read(&mut [0]).unwrap(), 0);
                println!("argv intact");
            }
            "zero-output" => {
                io::stdout().write_all(&[b'a'; 80_000]).unwrap();
                io::stderr().write_all(&[0xff; 80_000]).unwrap();
                println!("stdout tail");
                eprintln!("stderr tail");
                std::process::exit(17);
            }
            "zero-sleep" => thread::sleep(Duration::from_secs(15)),
            "zero-tree" => {
                // The test must terminate this descendant even after the root exits.
                #[allow(clippy::zombie_processes)]
                let child = Command::new(env::current_exe().unwrap())
                    .args(args("zero-sleep"))
                    .creation_flags(CREATE_NO_WINDOW)
                    .spawn()
                    .unwrap();
                println!("descendant={}", child.id());
            }
            _ => {}
        }
    }

    fn run(input: &str, seconds: u64, cancel: &AtomicBool) -> Outcome {
        execute(
            &env::current_exe().unwrap().canonicalize().unwrap(),
            &args(input),
            &env::current_dir().unwrap().canonicalize().unwrap(),
            Duration::from_secs(seconds),
            cancel,
        )
        .unwrap()
    }

    #[test]
    fn project_path_is_data_and_multiline_commands_keep_their_quotes() -> Result<()> {
        let root = tempfile::tempdir()?;
        let cwd = root.path().join("a ' & $(exit 19) project");
        std::fs::create_dir(&cwd)?;
        let output = script(
            "Write-Output $env:T3CODE_PROJECT_ROOT\nWrite-Output '\"hi\" & | α'",
            &cwd.canonicalize()?,
            Duration::from_secs(10),
            &AtomicBool::new(false),
        )?;
        assert_eq!(output.status, "completed", "{}", output.detail);
        assert!(output.detail.contains("a ' & $(exit 19) project"));
        assert!(output.detail.contains("\"hi\" & | α"));
        Ok(())
    }

    #[test]
    fn quotes_arguments_and_closes_input() {
        let result = run(QUOTED, 5, &AtomicBool::new(false));
        assert_eq!(result.status, "completed", "{}", result.detail);
        assert!(result.detail.contains("argv intact"), "{}", result.detail);
    }

    #[test]
    fn bounds_both_logs_and_reports_nonzero_exit() {
        let result = run("zero-output", 5, &AtomicBool::new(false));
        assert_eq!(result.status, "failed");
        assert!(result.detail.starts_with("Exit code 17"));
        assert_eq!(result.detail.matches("[truncated]").count(), 2);
        assert!(result.detail.contains("stdout tail"));
        assert!(result.detail.contains("stderr tail"));
        assert!(result.detail.len() < 64 * 1024);
    }

    #[test]
    fn timeout_stops_descendants_after_root_exit() {
        let result = run("zero-tree", 2, &AtomicBool::new(false));
        assert_eq!(result.status, "timeout", "{}", result.detail);
        let pid: u32 = result
            .detail
            .split_once("descendant=")
            .unwrap()
            .1
            .lines()
            .next()
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        // The job's active count can reach zero just before Windows signals
        // the last process handle. Allow final teardown under load but stay
        // well below the fixture's natural 15 second lifetime.
        // SAFETY: Only wait on the fixture process's synchronize handle.
        unsafe {
            let raw = OpenProcess(PROCESS_SYNCHRONIZE, 0, pid);
            if !raw.is_null() {
                let handle = OwnedHandle::from_raw_handle(raw);
                assert_eq!(
                    WaitForSingleObject(handle.as_raw_handle(), 3000),
                    WAIT_OBJECT_0
                );
            }
        }
    }

    #[test]
    fn handles_cancellation_before_and_after_launch() {
        let flag = AtomicBool::new(true);
        assert_eq!(run("zero-sleep", 5, &flag).status, "stopped");
        flag.store(false, Ordering::Release);
        thread::scope(|scope| {
            scope.spawn(|| {
                thread::sleep(Duration::from_millis(250));
                flag.store(true, Ordering::Release);
            });
            let result = run("zero-sleep", 5, &flag);
            assert_eq!(result.status, "stopped", "{}", result.detail);
            assert!(result.detail.starts_with("Exit code"));
        });
    }

    #[test]
    fn closing_job_handle_ends_a_running_action() {
        let (job, process, _stdout, _stderr) = launch(
            &env::current_exe().unwrap(),
            &args("zero-sleep"),
            &env::current_dir().unwrap(),
            &AtomicBool::new(false),
        )
        .unwrap()
        .unwrap();
        drop(job);
        // SAFETY: The process handle is still owned by this test.
        unsafe {
            assert_eq!(
                WaitForSingleObject(process.as_raw_handle(), 3000),
                WAIT_OBJECT_0
            );
        }
    }

    #[test]
    fn rejects_shell_lookup_and_nul() {
        let cwd = env::current_dir().unwrap();
        let cancel = AtomicBool::new(false);
        assert!(launch(Path::new("program.exe"), &[], &cwd, &cancel).is_err());
        assert!(launch(&cwd.join("test.cmd"), &[], &cwd, &cancel).is_err());
        assert!(launch(
            &env::current_exe().unwrap(),
            &["bad\0arg".into()],
            &cwd,
            &cancel
        )
        .is_err());
    }
}
