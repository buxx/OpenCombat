use std::{
    collections::VecDeque,
    io::{BufRead, BufReader, Read, Write},
    process::{Command, Stdio},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

use chrono::{DateTime, Utc};
use oc_metrics::{
    MAX_OUTPUT_SIZE,
    event::{EVENTS_ENV, Event},
    report::{Exit, TimedEvent},
};

const DRAIN_DELAY: Duration = Duration::from_secs(2);

#[derive(Debug)]
pub struct Run {
    pub started_at: DateTime<Utc>,
    pub ended_at: DateTime<Utc>,
    pub exit: Exit,
    pub events: Vec<TimedEvent>,
    /// Last lines of output (standard output and error, mixed), event lines excluded
    pub output: Tail,
}

#[derive(Debug, Clone, Copy)]
enum Stream {
    Out,
    Err,
}

enum Message {
    Line(String),
    Event(Event),
    Exited(Exit),
}

/// Run `command` (its standard input is the launcher one) until it exits
pub fn run(mut command: Command) -> Run {
    let started_at = Utc::now();
    command
        .env(EVENTS_ENV, "1")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(error) => {
            let error = format!("Start {}: {error}", command.get_program().display());
            eprintln!("{error}");
            return Run {
                started_at,
                ended_at: Utc::now(),
                exit: Exit::NotStarted { error },
                events: vec![],
                output: Tail::new(MAX_OUTPUT_SIZE),
            };
        }
    };

    let (sender, receiver) = mpsc::channel();
    if let Some(stdout) = child.stdout.take() {
        read(stdout, Stream::Out, sender.clone());
    }
    if let Some(stderr) = child.stderr.take() {
        read(stderr, Stream::Err, sender.clone());
    }
    thread::spawn(move || {
        let exit = match child.wait() {
            Ok(status) => Exit::from(status),
            Err(_) => Exit::Unknown,
        };
        let _ = sender.send(Message::Exited(exit));
    });

    let mut exit = None;
    let mut events = vec![];
    let mut output = Tail::new(MAX_OUTPUT_SIZE);
    let mut deadline = None;
    loop {
        let message = match deadline {
            None => receiver.recv().ok(),
            Some(deadline) => receiver
                .recv_timeout(deadline - Instant::now().min(deadline))
                .ok(),
        };
        // No more message: outputs closed and program exited, or drain delay elapsed
        let Some(message) = message else {
            break;
        };
        match message {
            Message::Line(line) => output.push(line),
            Message::Event(event) => events.push(TimedEvent {
                at: Utc::now(),
                event,
            }),
            Message::Exited(exit_) => {
                exit = Some(exit_);
                deadline = Some(Instant::now() + DRAIN_DELAY);
            }
        }
    }

    Run {
        started_at,
        ended_at: Utc::now(),
        exit: exit.unwrap_or(Exit::Unknown),
        events,
        output,
    }
}

/// Read lines of `source` in a thread: write them on launcher `stream`, send them
fn read(source: impl Read + Send + 'static, stream: Stream, sender: mpsc::Sender<Message>) {
    thread::spawn(move || {
        let mut source = BufReader::new(source);
        let mut buffer = vec![];
        loop {
            buffer.clear();
            match source.read_until(b'\n', &mut buffer) {
                Ok(0) | Err(_) => break,
                Ok(_) => {}
            }
            let line = String::from_utf8_lossy(&buffer);
            let message = match (stream, Event::from_line(&line)) {
                (Stream::Out, Some(Ok(event))) => Message::Event(event),
                _ => {
                    echo(stream, &buffer);
                    Message::Line(line.into_owned())
                }
            };
            if sender.send(message).is_err() {
                // Launcher stopped capturing (drain delay elapsed): only echo
                break;
            }
        }
        // Keep echoing what remains (processes still running after the program)
        let _ = std::io::copy(&mut source, &mut Echo(stream));
    });
}

fn echo(stream: Stream, bytes: &[u8]) {
    // Nothing to do if launcher outputs are closed
    let _ = match stream {
        Stream::Out => std::io::stdout().lock().write_all(bytes),
        Stream::Err => std::io::stderr().lock().write_all(bytes),
    };
}

struct Echo(Stream);

impl Write for Echo {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        echo(self.0, buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Last lines of a text, `max` bytes at most (the oldest line can be cut)
#[derive(Debug, Clone)]
pub struct Tail {
    lines: VecDeque<String>,
    size: usize,
    max: usize,
}

impl Tail {
    pub fn new(max: usize) -> Self {
        Self {
            lines: VecDeque::new(),
            size: 0,
            max,
        }
    }

    pub fn push(&mut self, line: String) {
        self.size += line.len();
        self.lines.push_back(line);
        while self.size > self.max && self.lines.len() > 1 {
            if let Some(oldest) = self.lines.pop_front() {
                self.size -= oldest.len();
            }
        }
    }

    pub fn text(&self) -> String {
        let text: String = self.lines.iter().map(String::as_str).collect();
        oc_metrics::report::tail(&text, self.max).to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tail_keeps_last_lines() {
        let mut tail = Tail::new(10);
        for line in ["aaaa\n", "bbbb\n", "cccc\n"] {
            tail.push(line.to_string());
        }

        assert_eq!(tail.text(), "bbbb\ncccc\n");
    }

    #[test]
    fn tail_cuts_too_long_line() {
        let mut tail = Tail::new(4);
        tail.push("abcdefgh".to_string());

        assert_eq!(tail.text(), "efgh");
    }

    #[cfg(unix)]
    fn shell(script: &str) -> Run {
        let mut command = Command::new("sh");
        command.args(["-c", script]);
        run(command)
    }

    #[cfg(unix)]
    #[test]
    fn capture_output_events_and_exit_code() {
        let event = Event::Error {
            message: "Map not found".into(),
        };
        let script = format!(
            "echo hello; echo '{}'; echo oops >&2; exit 3",
            event.to_line()
        );

        let run = shell(&script);

        assert_eq!(run.exit, Exit::Code { code: 3 });
        assert_eq!(
            run.events.into_iter().map(|e| e.event).collect::<Vec<_>>(),
            vec![event]
        );
        let output = run.output.text();
        assert!(output.contains("hello\n"), "{output}");
        assert!(output.contains("oops\n"), "{output}");
        assert!(!output.contains("@oc-metrics"), "{output}");
    }

    #[cfg(unix)]
    #[test]
    fn program_knows_it_is_launched() {
        let run = shell(&format!("test -n \"${EVENTS_ENV}\""));

        assert_eq!(run.exit, Exit::Success);
    }

    #[cfg(unix)]
    #[test]
    fn crash_by_signal() {
        let run = shell("kill -SEGV $$");

        assert_eq!(run.exit, Exit::Signal { signal: 11 });
    }

    #[cfg(unix)]
    #[test]
    fn output_of_started_processes_is_captured() {
        // Like battle gui started by basecamp: same output, exits after it
        let run = shell("(sleep 0.2; echo 'panicked at battle') & echo started");

        let output = run.output.text();
        assert!(output.contains("started"), "{output}");
        assert!(output.contains("panicked at battle"), "{output}");
    }

    #[cfg(unix)]
    #[test]
    fn processes_outliving_program_do_not_block() {
        let start = Instant::now();

        let run = shell("sleep 5 & echo started");

        assert_eq!(run.exit, Exit::Success);
        assert!(start.elapsed() < Duration::from_secs(10));
    }

    #[test]
    fn missing_program_is_not_started() {
        let run = run(Command::new("oc_launcher_test_missing_program"));

        assert!(
            matches!(run.exit, Exit::NotStarted { .. }),
            "{:?}",
            run.exit
        );
    }
}
