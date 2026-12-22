//! Runs a command in the background, without a terminal window.
use crate::base::*;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

/// No console window flashes up on Windows, and the command gets its own process group on Linux.
pub fn quiet(command: &mut Command) -> &mut Command {
    #[cfg(windows)]
    { use std::os::windows::process::CommandExt; command.creation_flags(0x0800_0000); }
    #[cfg(unix)]
    { use std::os::unix::process::CommandExt; command.process_group(0); }
    command
}

fn shell(command: &str) -> Command {
    if cfg!(windows) {
        let mut shell = Command::new("powershell.exe");
        let script = format!("[Console]::OutputEncoding=[Text.Encoding]::UTF8; {command}\nif ($null -ne $LASTEXITCODE) {{ exit $LASTEXITCODE }}");
        shell.args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-Command", &script]);
        shell
    } else {
        let mut shell = Command::new("bash");
        shell.args(["-lc", command]);
        shell
    }
}

/// Output goes to a file, so a background child that keeps the stream open cannot hang the call.
pub fn run(command: &str, cwd: Option<&str>, timeout: f64, cancel: &Cancel) -> Res<String> {
    static COUNT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let number = COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let log = state_dir().join(format!("shell-{}-{number}.log", std::process::id()));
    let result = run_into(&log, command, cwd, timeout, cancel);
    let _ = std::fs::remove_file(log);
    result
}

fn run_into(log: &std::path::Path, command: &str, cwd: Option<&str>, timeout: f64, cancel: &Cancel) -> Res<String> {
    let output = std::fs::File::create(log).map_err(|e| e.to_string())?;
    let errors = output.try_clone().map_err(|e| e.to_string())?;
    let mut child = quiet(shell(command).current_dir(expand(cwd.unwrap_or("~"))).stdin(Stdio::null()).stdout(output).stderr(errors))
        .spawn().map_err(|e| format!("The command could not start: {e}"))?;
    let end = Instant::now() + Duration::from_secs_f64(timeout);
    let status = loop {
        if let Some(status) = child.try_wait().map_err(|e| e.to_string())? { break Some(status) }
        if Instant::now() > end || cancel.is_set() { kill_tree(&mut child); break None }
        pause(0.05);
    };
    let text = clip(&String::from_utf8_lossy(&std::fs::read(log).unwrap_or_default()), 30_000);
    let ending = match status {
        Some(status) => format!("exit {}", status.code().unwrap_or(-1)),
        None => format!("stopped after {timeout} s or by the user"),
    };
    Ok(format!("{ending}\n{text}"))
}

pub fn kill_tree(child: &mut Child) {
    #[cfg(windows)]
    { let _ = quiet(Command::new("taskkill").args(["/T", "/F", "/PID", &child.id().to_string()])).output(); }
    #[cfg(unix)]
    unsafe { libc::kill(-(child.id() as i32), libc::SIGTERM); pause(0.4); libc::kill(-(child.id() as i32), libc::SIGKILL); }
    let _ = child.kill();
    let _ = child.wait();
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn returns_output_and_exit_code() {
        let _ = prepare_state();
        let text = run(if cfg!(windows) { "Write-Output 'ğü'; exit 3" } else { "echo ğü; exit 3" }, None, 30.0, &Cancel::default()).unwrap();
        assert!(text.starts_with("exit 3") && text.contains("ğü"), "{text}");
    }
    #[test] fn timeout_kills_children_too() {
        let _ = prepare_state();
        let started = Instant::now();
        let text = run(if cfg!(windows) { "ping -n 60 127.0.0.1" } else { "sleep 60 & sleep 60" }, None, 2.0, &Cancel::default()).unwrap();
        assert!(text.starts_with("stopped") && started.elapsed().as_secs() < 15, "{text}");
    }
}
