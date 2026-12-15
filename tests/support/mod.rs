//! A terminal fixture with a private tmux server and no caller environment.

use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::Path;
use std::process::{Command, Output};
use std::thread;
use std::time::{Duration, Instant};

use rustix::process::{Pid, Signal, kill_process};
use tempfile::TempDir;

const PANE: &str = "hud:0.0";
const WINDOW: &str = "hud:0";
const WAIT: Duration = Duration::from_secs(10);
const RESTORED: &str = "TTY_RESTORED";

pub struct Screen {
    dir: TempDir,
}

impl Screen {
    pub fn new() -> Self {
        let dir = tempfile::Builder::new()
            .prefix("hud-test-")
            .tempdir_in("/tmp")
            .unwrap();
        for path in ["bin", "home", "tmp"] {
            fs::create_dir(dir.path().join(path)).unwrap();
        }
        for name in ["cat", "head", "sleep", "stty"] {
            symlink(
                format!("/usr/bin/{name}"),
                dir.path().join("bin").join(name),
            )
            .unwrap();
        }
        let screen = Self { dir };
        screen.script(
            "bin/gh",
            "#!/bin/sh\nprintf '%s\\n' \"$*\" >> gh.calls\nexit 97\n",
        );
        screen.script(
            "run-hud",
            r#"#!/bin/sh
printf 'SHELL_BEFORE_HUD\n'
before=$(stty -g) || exit 93
if [ -n "${HUD_REDIRECT_STDOUT:-}" ]; then
    "$@" > hud.stdout
else
    "$@"
fi
result=$?
after=$(stty -g)
if [ "$before" = "$after" ]; then
    printf 'TTY_RESTORED\n'
else
    printf 'TTY_CHANGED\n'
fi
printf 'HUD_EXIT=%s\n' "$result"
IFS= read -r input
printf 'SHELL_READ=%s\n' "$input"
IFS= read -r input
"#,
        );
        screen
    }

    pub fn status_script(&self, body: &str) {
        self.script(
            "bin/brg",
            &format!(
                "#!/bin/sh\nprintf '<%s>' \"$@\" >> brg.calls\nprintf '\\n' >> brg.calls\n\
                 [ \"$#\" -eq 2 ] && [ \"$1\" = status ] && [ \"$2\" = --json ] || exit 98\n\
                 {body}\n"
            ),
        );
    }

    pub fn write(&self, path: &str, contents: &str) {
        let target = self.dir.path().join(path);
        let staged = target.with_extension("new");
        fs::write(&staged, contents).unwrap();
        fs::rename(staged, target).unwrap();
    }

    fn script(&self, path: &str, contents: &str) {
        self.write(path, contents);
        fs::set_permissions(
            self.dir.path().join(path),
            fs::Permissions::from_mode(0o755),
        )
        .unwrap();
    }

    fn tmux(&self) -> Command {
        let mut cmd = Command::new("/usr/bin/tmux");
        cmd.env_clear()
            .env("HOME", self.dir.path().join("home"))
            .env("PATH", self.dir.path().join("bin"))
            .env("TMPDIR", self.dir.path().join("tmp"))
            .env("SHELL", "/bin/sh")
            .env("LANG", "C.UTF-8")
            .args(["-f", "/dev/null", "-S"])
            .arg(self.dir.path().join("tmux.sock"));
        cmd
    }

    pub fn start(&self, width: u16, height: u16, env: &[(&str, &str)]) {
        let mut cmd = self.tmux();
        cmd.args(["new-session", "-d", "-s", "hud", "-c"])
            .arg(self.dir.path())
            .args(["-x", &width.to_string(), "-y", &height.to_string()]);
        for (key, value) in env {
            cmd.args(["-e", &format!("{key}={value}")]);
        }
        cmd.arg("/bin/sh")
            .arg(self.dir.path().join("run-hud"))
            .arg(env!("CARGO_BIN_EXE_brg-hud"));
        checked(cmd.output().unwrap());
    }

    fn call(&self, args: &[&str]) -> String {
        checked(self.tmux().args(args).output().unwrap())
    }

    fn capture(&self) -> String {
        self.call(&["capture-pane", "-p", "-t", PANE])
    }

    pub fn wait_for(&self, marker: &str) -> String {
        self.wait_until(marker, |frame| frame.contains(marker))
    }

    pub fn wait_until(&self, description: &str, ready: impl Fn(&str) -> bool) -> String {
        let deadline = Instant::now() + WAIT;
        loop {
            let frame = self.capture();
            if ready(&frame) {
                return frame;
            }
            assert!(
                Instant::now() < deadline,
                "missing {description:?}:\n{frame}"
            );
            thread::sleep(Duration::from_millis(25));
        }
    }

    pub fn resize(&self, width: u16, height: u16) {
        self.call(&[
            "resize-window",
            "-t",
            WINDOW,
            "-x",
            &width.to_string(),
            "-y",
            &height.to_string(),
        ]);
    }

    pub fn input(&self, keys: &[&str]) {
        let mut cmd = self.tmux();
        checked(
            cmd.args(["send-keys", "-t", PANE])
                .args(keys)
                .output()
                .unwrap(),
        );
    }

    pub fn check_shell(&self, exit_code: i32) {
        let frame = self.wait_for(&format!("HUD_EXIT={exit_code}"));
        assert!(frame.contains(RESTORED), "{frame}");
        assert!(frame.contains("SHELL_BEFORE_HUD"), "{frame}");
        let mode = self.call(&[
            "display-message",
            "-p",
            "-t",
            PANE,
            "#{alternate_on} #{cursor_flag}",
        ]);
        assert_eq!(mode.trim(), "0 1", "alternate screen or hidden cursor");
        self.input(&["ok", "Enter"]);
        self.wait_for("SHELL_READ=ok");
    }

    pub fn assert_calls(&self, count: usize) {
        assert_eq!(
            self.record("brg.calls"),
            "<status><--json>\n".repeat(count),
            "unexpected brg invocation"
        );
        assert_eq!(self.record("gh.calls"), "", "unexpected gh invocation");
    }

    pub fn assert_no_stdout(&self) {
        assert_eq!(self.record("hud.stdout"), "");
    }

    pub fn wait_for_pid(&self, file: &str) -> Pid {
        let deadline = Instant::now() + WAIT;
        loop {
            if let Some(pid) = Self::parse_pid(&self.record(file)) {
                return pid;
            }
            assert!(Instant::now() < deadline, "missing process record {file}");
            thread::sleep(Duration::from_millis(25));
        }
    }

    fn parse_pid(text: &str) -> Option<Pid> {
        text.trim().parse().ok().and_then(Pid::from_raw)
    }

    fn record(&self, file: &str) -> String {
        match fs::read_to_string(self.dir.path().join(file)) {
            Ok(contents) => contents,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(error) => panic!("cannot read {file}: {error}"),
        }
    }
}

impl Drop for Screen {
    fn drop(&mut self) {
        let _ = self.tmux().args(["kill-server"]).output();
        for file in ["slow.pid", "descendant.pid"] {
            if let Ok(text) = fs::read_to_string(self.dir.path().join(file))
                && let Some(pid) = Self::parse_pid(&text)
            {
                let environ = fs::read(format!("/proc/{}/environ", pid.as_raw_pid()));
                let home = self.dir.path().join("home");
                let home = [b"HOME=", home.as_os_str().as_encoded_bytes()].concat();
                if environ.is_ok_and(|bytes| bytes.split(|&byte| byte == 0).any(|v| v == home)) {
                    let _ = kill_process(pid, Signal::KILL);
                }
            }
        }
    }
}

pub fn check_frame(frame: &str, width: usize, height: usize) {
    let mut lines = frame.lines();
    assert!(lines.next().unwrap().contains("Needs you"), "{frame}");
    assert!(
        lines.last().unwrap().contains("q"),
        "missing footer:\n{frame}"
    );
    assert_eq!(frame.lines().count(), height);
    assert!(frame.lines().all(|line| line.chars().count() <= width));

    if let Some(path) = std::env::var_os("BRG_HUD_FRAME_DIR") {
        fs::write(
            Path::new(&path).join(format!("frame-1-{width}x{height}.txt")),
            frame,
        )
        .unwrap();
    }
}

pub fn assert_reaped(pid: Pid) {
    assert!(
        rustix::process::test_kill_process(pid).is_err(),
        "brg child {} is still present",
        pid.as_raw_pid()
    );
}

pub fn assert_stopped(pid: Pid) {
    let deadline = Instant::now() + Duration::from_secs(1);
    loop {
        let status = fs::read_to_string(format!("/proc/{}/stat", pid.as_raw_pid()));
        if status.is_ok_and(|text| !text.contains(") Z ")) {
            assert!(
                Instant::now() < deadline,
                "descendant {pid:?} is still running"
            );
            thread::sleep(Duration::from_millis(10));
        } else {
            return;
        }
    }
}

fn checked(out: Output) -> String {
    assert!(
        out.status.success(),
        "tmux failed ({}): {}",
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap()
}
