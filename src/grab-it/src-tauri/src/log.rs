use std::{fmt::Arguments, io::Write};

macro_rules! eprintln {
    ($($message:tt)+) => {
        $crate::log::line(format_args!($($message)+))
    };
}

pub fn line(message: Arguments<'_>) {
    let _ = writeln!(std::io::stderr(), "{message}");
}

#[cfg(test)]
mod tests {
    use std::process::{Command, Stdio};

    const CHILD: &str = "GRAB_IT_LOG_TEST_CHILD";

    #[test]
    fn a_log_line_nobody_can_read_does_not_end_the_app() {
        if std::env::var_os(CHILD).is_some() {
            let mut started = String::new();
            std::io::stdin().read_line(&mut started).unwrap();
            eprintln!("Grab-it: {}", "nobody reads this");
            return;
        }
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "--nocapture",
                "log::tests::a_log_line_nobody_can_read_does_not_end_the_app",
            ])
            .env(CHILD, "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        drop(child.stderr.take());
        drop(child.stdin.take());
        assert!(child.wait().unwrap().success());
    }
}
